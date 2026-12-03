"""Local Discord voice transcription with non-punitive Voice AutoMod review alerts."""

import asyncio
import io
import os
import re
import threading
import time
import wave
from collections import defaultdict
from datetime import datetime

import discord
from discord import app_commands
from discord.ext import commands, tasks, voice_recv

from core.config import TRANSCRIPTS_DIR, TRANSCRIPT_RETENTION_DAYS
from core.badwords import find_bad_word
from core.channelnames import find_channel
from core.logging import logger
from core.permissions import can_manage_bot

try:
    from faster_whisper import WhisperModel
except Exception:
    WhisperModel = None

CHUNK_SECONDS = max(3, int(os.environ.get("VOICE_TRANSCRIBE_CHUNK_SECONDS", "5")))
WHISPER_MODEL = os.environ.get("VOICE_WHISPER_MODEL", "base")
WHISPER_DEVICE = os.environ.get("VOICE_WHISPER_DEVICE", "cpu")
WHISPER_COMPUTE_TYPE = os.environ.get("VOICE_WHISPER_COMPUTE_TYPE", "int8")
VOICE_REVIEW_COOLDOWN = max(10, int(os.environ.get("VOICE_REVIEW_COOLDOWN", "30")))


def _purge_expired_transcripts(now: float | None = None) -> int:
    """Delete transcript files older than the configured retention period."""
    cutoff = (time.time() if now is None else now) - TRANSCRIPT_RETENTION_DAYS * 86400
    deleted = 0
    if not TRANSCRIPTS_DIR.exists():
        return deleted
    for path in TRANSCRIPTS_DIR.rglob("*.txt"):
        try:
            if path.is_symlink() or not path.is_file():
                continue
            if path.stat().st_mtime < cutoff:
                path.unlink()
                deleted += 1
        except OSError:
            logger.warning("Transkript konnte nicht gemäß Aufbewahrungsfrist gelöscht werden: %s", path)
    return deleted


class TranscriptionSink(voice_recv.AudioSink):
    def __init__(self, loop, on_chunk):
        super().__init__()
        self.loop = loop
        self.on_chunk = on_chunk
        self.buffers = defaultdict(bytearray)
        self.lock = threading.Lock()
        self.target_bytes = 48000 * 2 * 2 * CHUNK_SECONDS

    def write(self, user, data):
        if user is None or getattr(user, "bot", False):
            return
        pcm = getattr(data, "pcm", None)
        if not pcm:
            return
        with self.lock:
            buf = self.buffers[int(user.id)]
            buf.extend(pcm)
            if len(buf) < self.target_bytes:
                return
            payload = bytes(buf)
            del buf[:]
        asyncio.run_coroutine_threadsafe(self.on_chunk(user, payload), self.loop)

    def cleanup(self):
        with self.lock:
            self.buffers.clear()


class VoiceCog(commands.Cog):
    voice = app_commands.Group(name="voice", description="Voice-Channel und Transkription")

    def __init__(self, bot):
        self.bot = bot
        self.sessions = {}
        self._model = None
        self._model_lock = threading.Lock()
        self._review_last_alert = {}

    async def cog_load(self):
        if not self._purge_old_transcripts.is_running():
            self._purge_old_transcripts.start()

    def cog_unload(self):
        self._purge_old_transcripts.cancel()

    @tasks.loop(hours=24)
    async def _purge_old_transcripts(self):
        try:
            deleted = await asyncio.to_thread(_purge_expired_transcripts)
        except Exception:
            logger.exception("Transkript-Aufräumen fehlgeschlagen")
            return
        if deleted:
            logger.info("Aufbewahrungsfrist: %s alte Transkriptdatei(en) gelöscht.", deleted)

    @_purge_old_transcripts.before_loop
    async def _before_transcript_purge(self):
        await self.bot.wait_until_ready()

    def _get_model(self):
        if WhisperModel is None:
            raise RuntimeError("faster-whisper ist nicht installiert. requirements.txt neu installieren.")
        if self._model is None:
            with self._model_lock:
                if self._model is None:
                    print(f"[VOICE STT] Lade {WHISPER_MODEL} ({WHISPER_DEVICE}/{WHISPER_COMPUTE_TYPE}) ...")
                    self._model = WhisperModel(WHISPER_MODEL, device=WHISPER_DEVICE, compute_type=WHISPER_COMPUTE_TYPE)
                    print("[VOICE STT] Modell geladen.")
        return self._model

    @staticmethod
    def _safe_name(name):
        name = re.sub(r"[^A-Za-z0-9ÄÖÜäöüß _-]+", "", name).strip()
        return re.sub(r"\s+", "_", name)[:60] or "Unbekannt"

    def _folder(self, session):
        return TRANSCRIPTS_DIR / str(session["guild_id"]) / session["started_at"].strftime("%Y-%m-%d")

    def _path(self, session):
        speakers = sorted(session["speakers"].values(), key=str.casefold)
        names = "_und_".join(self._safe_name(x) for x in speakers) or "Unbekannt"
        stamp = session["started_at"].strftime("%Y-%m-%d_%H-%M-%S")
        return self._folder(session) / f"{names}_{stamp}.txt"

    def _save_line(self, session, speaker, text):
        session["speakers"][int(session["current_user_id"])] = speaker
        new_path = self._path(session)
        old_path = session.get("path")
        new_path.parent.mkdir(parents=True, exist_ok=True)
        if old_path and old_path.exists() and old_path != new_path:
            try:
                old_path.rename(new_path)
            except OSError:
                if new_path.exists():
                    with old_path.open("r", encoding="utf-8") as src, new_path.open("a", encoding="utf-8") as dst:
                        dst.write(src.read())
                    old_path.unlink(missing_ok=True)
        if not new_path.exists():
            speakers = ", ".join(sorted(session["speakers"].values(), key=str.casefold))
            new_path.write_text(
                "Discord Voice-Transkript\n"
                f"Server-ID: {session['guild_id']}\n"
                f"Start: {session['started_at'].isoformat(timespec='seconds')}\n"
                f"Sprecher: {speakers}\n"
                f"{'=' * 60}\n\n", encoding="utf-8")
        timestamp = datetime.now().strftime("%H:%M:%S")
        with new_path.open("a", encoding="utf-8") as handle:
            handle.write(f"[{timestamp}] {speaker}: {text}\n")
        session["path"] = new_path

    async def _send_review_alert(self, session, user, text):
        """Meldet einen möglichen Voice-Verstoß nur zur menschlichen Prüfung."""
        word = find_bad_word(text)
        if not word:
            return
        if user.guild_permissions.administrator or user.guild_permissions.manage_guild:
            return
        role = discord.utils.get(session["guild"].roles, name="Moderator")
        if role is None:
            return
        key = (session["guild_id"], int(user.id), word.casefold())
        now = asyncio.get_running_loop().time()
        last = self._review_last_alert.get(key, 0.0)
        if now - last < VOICE_REVIEW_COOLDOWN:
            return
        self._review_last_alert[key] = now

        review = find_channel(session["guild"], "bad-word-log")
        if not isinstance(review, discord.TextChannel):
            return
        clean_user = discord.utils.escape_markdown(user.display_name)
        clean_text = discord.utils.escape_markdown(text[:1500])
        embed = discord.Embed(
            title="🎙️ Voice AutoMod – Prüfung erforderlich",
            description=clean_text,
            color=discord.Color.orange(),
            timestamp=discord.utils.utcnow(),
        )
        embed.set_author(name=f"{user} ({user.id})", icon_url=user.display_avatar.url)
        embed.add_field(name="Voice-Channel", value=session["vc"].channel.mention, inline=True)
        embed.add_field(name="Erkannte Regel", value=f"`{discord.utils.escape_markdown(word)}`", inline=True)
        embed.add_field(name="Aktion", value="Keine automatische Strafe – bitte manuell prüfen.", inline=False)
        try:
            await review.send(
                content=role.mention,
                embed=embed,
                allowed_mentions=discord.AllowedMentions(roles=True, users=False, everyone=False),
            )
        except discord.HTTPException:
            pass

    @staticmethod
    def _has_manage_permission(interaction):
        return isinstance(interaction.user, discord.Member) and can_manage_bot(interaction.user)

    @voice.command(name="join", description="Bot kommt in deinen Voice-Channel")
    @app_commands.checks.has_permissions(manage_guild=True)
    async def join(self, interaction: discord.Interaction):
        if not self._has_manage_permission(interaction):
            await interaction.response.send_message("❌ Nur Server-Admins/Manager dürfen Voice-Überwachung starten.", ephemeral=True)
            return
        if not interaction.guild or not interaction.user.voice or not interaction.user.voice.channel:
            await interaction.response.send_message("Du musst auf einem Server in einem Voice-Channel sein.", ephemeral=True)
            return
        channel = interaction.user.voice.channel
        await interaction.response.defer(ephemeral=True)
        vc = interaction.guild.voice_client
        try:
            if vc and vc.is_connected():
                if vc.channel.id != channel.id:
                    await vc.move_to(channel)
            else:
                await channel.connect(cls=voice_recv.VoiceRecvClient)
            await interaction.followup.send(f"🔊 Ich bin jetzt in **{channel.name}**.", ephemeral=True)
        except Exception as exc:
            await interaction.followup.send(f"❌ Voice-Verbindung fehlgeschlagen: `{str(exc)[:300]}`", ephemeral=True)

    @voice.command(name="leave", description="Bot verlässt den Voice-Channel")
    @app_commands.checks.has_permissions(manage_guild=True)
    async def leave(self, interaction: discord.Interaction):
        if not self._has_manage_permission(interaction):
            await interaction.response.send_message("❌ Nur Server-Admins/Manager dürfen Voice-Überwachung stoppen.", ephemeral=True)
            return
        session = self.sessions.pop(interaction.guild_id, None)
        if session:
            session["enabled"] = False
            try:
                session["vc"].stop_listening()
            except Exception:
                pass
        vc = interaction.guild.voice_client if interaction.guild else None
        if vc:
            try:
                await vc.disconnect()
            except Exception:
                pass
        await interaction.response.send_message("👋 Voice verlassen und Transkription beendet.", ephemeral=True)

    @voice.command(name="transcribe", description="Startet oder stoppt die Live-Transkription")
    @app_commands.describe(enabled="True = starten, False = stoppen", channel="Textkanal für das Live-Transkript")
    @app_commands.checks.has_permissions(manage_guild=True)
    async def transcribe(self, interaction: discord.Interaction, enabled: bool, channel: discord.TextChannel | None = None):
        if not self._has_manage_permission(interaction):
            await interaction.response.send_message("❌ Nur Server-Admins/Manager dürfen Voice-Überwachung starten.", ephemeral=True)
            return
        if not interaction.guild:
            await interaction.response.send_message("Nur auf einem Server möglich.", ephemeral=True)
            return
        if not interaction.user.voice or not interaction.user.voice.channel:
            await interaction.response.send_message("Du musst in einem Voice-Channel sein.", ephemeral=True)
            return

        if not enabled:
            session = self.sessions.pop(interaction.guild_id, None)
            if session:
                session["enabled"] = False
                try:
                    session["vc"].stop_listening()
                except Exception:
                    pass
                path = session.get("path")
                await interaction.response.send_message("🛑 Transkription gestoppt." + (f" Gespeichert: `{path}`" if path else " Noch kein Text erkannt."), ephemeral=True)
            else:
                await interaction.response.send_message("🛑 Es läuft keine Transkription.", ephemeral=True)
            return

        try:
            self._get_model()
        except Exception as exc:
            await interaction.response.send_message(f"❌ Lokale Transkription nicht verfügbar: `{str(exc)[:300]}`", ephemeral=True)
            return

        target = channel or interaction.channel
        if not isinstance(target, discord.TextChannel):
            await interaction.response.send_message("Bitte einen normalen Textkanal angeben.", ephemeral=True)
            return

        vc = interaction.guild.voice_client
        if not vc or not vc.is_connected():
            try:
                vc = await interaction.user.voice.channel.connect(cls=voice_recv.VoiceRecvClient)
            except Exception as exc:
                await interaction.response.send_message(f"❌ Konnte Voice nicht beitreten: `{str(exc)[:300]}`", ephemeral=True)
                return
        if not isinstance(vc, voice_recv.VoiceRecvClient):
            await interaction.response.send_message("❌ Der vorhandene Voice-Client unterstützt kein Voice Receive.", ephemeral=True)
            return

        old = self.sessions.get(interaction.guild_id)
        if old:
            old["enabled"] = False
            try:
                old["vc"].stop_listening()
            except Exception:
                pass

        now = datetime.now()
        session = {
            "enabled": True, "vc": vc, "channel": target, "guild": interaction.guild,
            "guild_id": interaction.guild_id, "started_at": now, "speakers": {},
            "path": None, "current_user_id": None,
        }
        loop = asyncio.get_running_loop()

        async def on_chunk(user, pcm):
            if not session["enabled"]:
                return
            session["current_user_id"] = int(user.id)
            try:
                text = await asyncio.to_thread(self._transcribe_pcm, pcm)
            except Exception as exc:
                print(f"[VOICE STT] {exc}")
                return
            if not text:
                return
            self._save_line(session, user.display_name, text)
            await self._send_review_alert(session, user, text)
            try:
                await target.send(f"🎙️ **{discord.utils.escape_markdown(user.display_name)}:** {text[:1800]}")
            except discord.HTTPException:
                pass

        sink = TranscriptionSink(loop, on_chunk)
        session["sink"] = sink
        self.sessions[interaction.guild_id] = session
        vc.listen(sink)
        await interaction.response.send_message(
            f"📝 **Live-Transkription gestartet!** Ausgabe: {target.mention}\n"
            f"💾 Dateien: `{self._folder(session)}`\n"
            "🛡️ Voice AutoMod: mögliche Treffer werden nur zur manuellen Prüfung in #bad-word-log gemeldet und lösen keine automatische Strafe aus."
        )

    @voice.command(name="status", description="Zeigt den Voice-Status")
    async def status(self, interaction: discord.Interaction):
        vc = interaction.guild.voice_client if interaction.guild else None
        session = self.sessions.get(interaction.guild_id)
        if not vc or not vc.is_connected():
            await interaction.response.send_message("🔴 Nicht im Voice-Channel", ephemeral=True)
            return
        text = f"🟢 **{vc.channel.name}**\n📝 Transkription: **{'AN' if session and session.get('enabled') else 'AUS'}**"
        if session:
            text += f"\n👥 Sprecher: {len(session['speakers'])}"
            if session.get("path"):
                text += f"\n💾 `{session['path'].name}`"
        await interaction.response.send_message(text, ephemeral=True)

    @voice.command(name="history", description="Zeigt die gespeicherten Transkripte dieses Servers")
    @app_commands.checks.has_permissions(manage_guild=True)
    async def history(self, interaction: discord.Interaction):
        if not self._has_manage_permission(interaction):
            await interaction.response.send_message("❌ Nur Server-Admins/Manager dürfen Transkript-History sehen.", ephemeral=True)
            return
        folder = TRANSCRIPTS_DIR / str(interaction.guild_id)
        files = sorted(folder.rglob("*.txt"), key=lambda p: p.stat().st_mtime, reverse=True) if folder.exists() else []
        if not files:
            await interaction.response.send_message("📂 Noch keine Transkripte gespeichert.", ephemeral=True)
            return
        lines = [f"📚 **Letzte {min(20, len(files))} Transkripte:**"]
        lines.extend(f"• `{p.relative_to(folder)}`" for p in files[:20])
        await interaction.response.send_message("\n".join(lines), ephemeral=True)

    @voice.command(name="clear", description="Löscht alle Transkripte dieses Servers")
    @app_commands.checks.has_permissions(manage_guild=True)
    async def clear(self, interaction: discord.Interaction):
        if not self._has_manage_permission(interaction):
            await interaction.response.send_message("❌ Nur Server-Admins/Manager dürfen Transkripte löschen.", ephemeral=True)
            return
        folder = TRANSCRIPTS_DIR / str(interaction.guild_id)
        count = 0
        if folder.exists():
            for path in folder.rglob("*.txt"):
                try:
                    path.unlink()
                    count += 1
                except OSError:
                    pass
        await interaction.response.send_message(f"🗑️ **{count}** Transkript-Datei(en) gelöscht.", ephemeral=True)

    def _transcribe_pcm(self, pcm):
        model = self._get_model()
        wav = io.BytesIO()
        with wave.open(wav, "wb") as wf:
            wf.setnchannels(2)
            wf.setsampwidth(2)
            wf.setframerate(48000)
            wf.writeframes(pcm)
        wav.seek(0)
        segments, _ = model.transcribe(wav, beam_size=5, vad_filter=True)
        return " ".join(s.text.strip() for s in segments if s.text.strip()).strip()


async def setup(bot):
    await bot.add_cog(VoiceCog(bot))
