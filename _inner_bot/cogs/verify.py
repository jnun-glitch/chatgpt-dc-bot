"""Verifizierung: verify, verified, verify-link, verify-unlink, verify-check."""
import time
from datetime import datetime, timedelta
import discord
from discord import app_commands
from discord.ext import commands
from core.config import VERIFY_CHANNEL_ID, VERIFIED_ROLE_NAME, _is_owner
from core.db import get_db, check_rate_limit, reset_rate_limit, log_verification
from core.utils import _is_allowed_channel
from core.logging import logger


class VerifyCog(commands.Cog):
    """Website-Verifizierung und Account-Verknüpfung."""

    def __init__(self, bot: commands.Bot):
        self.bot = bot

    @app_commands.command(name='verify', description='Verifiziere dich mit deinem Code von der Website')
    @app_commands.describe(code='Dein Verifizierungscode')
    async def cmd_verify(self, interaction: discord.Interaction, code: str):
        embed = discord.Embed(
            title=f'Hallo {interaction.user.display_name}!',
            description='Ich überprüfe deinen Code...',
            color=discord.Color.blurple()
        )
        await interaction.response.send_message(embed=embed, ephemeral=True)

        if not _is_allowed_channel(interaction):
            ch = self.bot.get_channel(VERIFY_CHANNEL_ID)
            ch_name = ch.mention if ch else f'#{VERIFY_CHANNEL_ID}'
            await interaction.edit_original_response(
                embed=discord.Embed(
                    title=f'Hallo {interaction.user.display_name}!',
                    description=f'❌ Dieser Befehl ist nur in {ch_name} erlaubt.',
                    color=discord.Color.red()
                )
            )
            return

        guild = interaction.guild
        if guild is None:
            await interaction.edit_original_response(
                embed=discord.Embed(title='Fehler', description='Verifizierung ist nur auf einem Server möglich.', color=discord.Color.red())
            )
            return

        user_id = str(interaction.user.id)

        blocked, remaining = check_rate_limit(user_id)
        if blocked:
            minutes = remaining // 60
            seconds = remaining % 60
            embed = discord.Embed(
                title='Rate Limit',
                description=f'Zu viele Versuche. Warte **{minutes}m {seconds}s**.',
                color=discord.Color.orange()
            )
            await interaction.edit_original_response(embed=embed)
            return

        clean_code = code.strip().upper()

        if len(clean_code) != 6:
            embed = discord.Embed(title='Ungültiger Code', description='Der Code muss **6 Zeichen** lang sein.', color=discord.Color.red())
            await interaction.edit_original_response(embed=embed)
            return

        conn = get_db()
        try:
            cursor = conn.cursor()
            cursor.execute('SELECT * FROM verify_codes WHERE code = ?', (clean_code,))
            row = cursor.fetchone()
        except Exception:
            conn.rollback()
            logger.exception('Verify code lookup failed')
            await interaction.edit_original_response(
                embed=discord.Embed(title='Fehler', description='Ein Fehler ist aufgetreten. Bitte versuche es später erneut.', color=discord.Color.red())
            )
            return
        finally:
            conn.close()

        if row is None:
            log_verification(user_id, clean_code, False, 'Code not found')
            await interaction.edit_original_response(
                embed=discord.Embed(title='Verifizierung fehlgeschlagen', description='Code nicht gefunden. Überprüfe den Code auf der Website.', color=discord.Color.red())
            )
            return
        if row['used']:
            log_verification(user_id, clean_code, False, 'Already used')
            await interaction.edit_original_response(
                embed=discord.Embed(title='Verifizierung fehlgeschlagen', description='Dieser Code wurde bereits benutzt.', color=discord.Color.red())
            )
            return
        if datetime.fromisoformat(row['expires_at']) < datetime.now():
            log_verification(user_id, clean_code, False, 'Expired')
            await interaction.edit_original_response(
                embed=discord.Embed(title='Verifizierung fehlgeschlagen', description='Dieser Code ist abgelaufen. Bitte generiere einen neuen Code auf der Website.', color=discord.Color.red())
            )
            return

        role = discord.utils.get(guild.roles, name=VERIFIED_ROLE_NAME)
        bot_member = guild.me
        if role is None:
            await interaction.edit_original_response(
                embed=discord.Embed(title='Fehler', description='Verified-Rolle nicht gefunden. Bitte admin informieren.', color=discord.Color.red())
            )
            return
        if bot_member is None or not bot_member.guild_permissions.manage_roles or not role.is_assignable():
            await interaction.edit_original_response(
                embed=discord.Embed(title='Fehler', description='Der Bot kann die Verified-Rolle nicht vergeben. Bitte Rollenposition und Berechtigung prüfen.', color=discord.Color.red())
            )
            return

        already_had_role = role in getattr(interaction.user, 'roles', ())
        if not already_had_role:
            try:
                await interaction.user.add_roles(role, reason='Website-Verifizierung')
            except Exception:
                logger.exception('Verified-Rolle konnte nicht vergeben werden.')
                await interaction.edit_original_response(
                    embed=discord.Embed(title='Fehler', description='Die Verified-Rolle konnte nicht vergeben werden. Bitte Berechtigung und Rollenposition prüfen.', color=discord.Color.red())
                )
                return

        website_username = row['username']
        conn = get_db()
        failure_reason = None
        try:
            cursor = conn.cursor()
            cursor.execute('BEGIN IMMEDIATE')
            cursor.execute('SELECT username, expires_at, used FROM verify_codes WHERE code = ?', (clean_code,))
            current = cursor.fetchone()
            if current is None:
                failure_reason = 'Code not found'
            elif current['used']:
                failure_reason = 'Already used'
            elif datetime.fromisoformat(current['expires_at']) < datetime.now():
                failure_reason = 'Expired'
            else:
                cursor.execute(
                    'SELECT 1 FROM discord_links WHERE discord_user_id = ? AND confirmed = TRUE LIMIT 1',
                    (user_id,),
                )
                if cursor.fetchone() is not None:
                    failure_reason = 'Discord account already linked'
                else:
                    cursor.execute(
                        'SELECT 1 FROM discord_links WHERE website_username = ? COLLATE NOCASE AND confirmed = TRUE LIMIT 1',
                        (current['username'],),
                    )
                    if cursor.fetchone() is not None:
                        failure_reason = 'Website account already linked'

            if failure_reason is None:
                cursor.execute(
                    'UPDATE verify_codes SET used = TRUE WHERE code = ? AND used = FALSE',
                    (clean_code,),
                )
                if cursor.rowcount != 1:
                    failure_reason = 'Already used'
                else:
                    website_username = current['username']
                    cursor.execute(
                        'DELETE FROM discord_links WHERE website_username = ? AND confirmed = FALSE',
                        (website_username,),
                    )
                    expires_at = datetime.now() + timedelta(hours=24)
                    cursor.execute(
                        'INSERT INTO discord_links (code, website_username, discord_username, discord_user_id, confirmed, expires_at) VALUES (?, ?, ?, ?, TRUE, ?)',
                        ('LINKED_' + clean_code, website_username, str(interaction.user), user_id, expires_at),
                    )
                    conn.commit()

            if failure_reason is not None:
                conn.rollback()
        except Exception:
            conn.rollback()
            if not already_had_role:
                try:
                    await interaction.user.remove_roles(role, reason='Verifizierungsdatenbank-Update fehlgeschlagen')
                except Exception:
                    logger.exception('Verified-Rolle konnte nach fehlgeschlagenem Datenbank-Update nicht zurückgenommen werden.')
            logger.exception('Verify transaction failed')
            await interaction.edit_original_response(
                embed=discord.Embed(title='Fehler', description='Ein Fehler ist aufgetreten. Bitte versuche es später erneut.', color=discord.Color.red())
            )
            return
        finally:
            conn.close()

        if failure_reason is not None:
            if not already_had_role:
                try:
                    await interaction.user.remove_roles(role, reason='Verifizierungscode nicht mehr gültig')
                except Exception:
                    logger.exception('Verified-Rolle konnte nach abgelehntem Verifizierungscode nicht zurückgenommen werden.')
            log_verification(user_id, clean_code, False, failure_reason)
            if failure_reason == 'Discord account already linked':
                description = 'Dein Discord-Konto ist bereits mit einem Website-Konto verknüpft.'
            elif failure_reason == 'Website account already linked':
                description = 'Dieses Website-Konto ist bereits mit einem anderen Discord-Konto verknüpft.'
            else:
                description = 'Der Code ist nicht mehr gültig. Bitte prüfe ihn und versuche es erneut.'
            await interaction.edit_original_response(
                embed=discord.Embed(title='Verifizierung fehlgeschlagen', description=description, color=discord.Color.red())
            )
            return

        reset_rate_limit(user_id)
        log_verification(user_id, clean_code, True, f'Website user: {website_username}')
        embed = discord.Embed(
            title=f'Hallo {interaction.user.display_name}! Verifizierung erfolgreich',
            description=(
                f'Willkommen! Du hast jetzt die **{VERIFIED_ROLE_NAME}**-Rolle!\n\n'
                f'**Website-Account:** {website_username}\n'
                f'**Discord:** {interaction.user}\n\n'
                f'Nutze jetzt /ask um Fragen zu stellen oder /generate um ein Spiel zu erstellen!'
            ),
            color=discord.Color.green()
        )
        await interaction.edit_original_response(embed=embed)

    @app_commands.command(name='verified', description='Zeige die letzten Verifizierungen (Bot-Owner)')
    async def cmd_verified(self, interaction: discord.Interaction):
        if not _is_owner(interaction.user):
            await interaction.response.send_message('Keine Berechtigung. Die globale Verifizierungsliste ist nur für den Bot-Owner verfügbar.', ephemeral=True)
            return
        try:
            conn = get_db()
            cursor = conn.cursor()
            cursor.execute(
                'SELECT discord_user_id, discord_username, website_username, created_at FROM discord_links WHERE confirmed = TRUE ORDER BY created_at DESC LIMIT 20'
            )
            rows = cursor.fetchall()
            cursor.execute('SELECT COUNT(*) FROM discord_links WHERE confirmed = TRUE')
            total = cursor.fetchone()[0]
            conn.close()

            if not rows:
                embed = discord.Embed(
                    title='Verifizierte User',
                    description='Noch keine verifizierten User gefunden.',
                    color=discord.Color.greyple()
                )
                await interaction.response.send_message(embed=embed, ephemeral=True)
                return

            lines = []
            for i, row in enumerate(rows, 1):
                created = row['created_at'][:10] if row['created_at'] else '?'
                lines.append(f'**{i}.** {row["discord_username"]} ({row["discord_user_id"]}) → {row["website_username"]} | {created}')

            description = '\n'.join(lines)
            if len(description) > 4000:
                description = description[:4000] + '\n...'

            embed = discord.Embed(
                title=f'Verifizierte User ({total})',
                description=description,
                color=discord.Color.green()
            )
            embed.set_footer(text='Nur für dich sichtbar · letzte 20 Einträge')
            await interaction.response.send_message(embed=embed, ephemeral=True)

        except Exception as e:
            logger.error(f'Verified list error: {e}')
            embed = discord.Embed(title='Fehler', description=str(e)[:200], color=discord.Color.red())
            await interaction.response.send_message(embed=embed, ephemeral=True)

    @app_commands.command(name='verify-link', description='Verknüpfe deinen Website-Account mit Discord')
    @app_commands.describe(username='Dein Scratch-Benutzername auf der Website')
    async def cmd_verify_link(self, interaction: discord.Interaction, username: str):
        user_id = str(interaction.user.id)
        clean_username = username.strip()

        if len(clean_username) < 2 or len(clean_username) > 30:
            embed = discord.Embed(title='Ungültiger Name', description='Der Benutzername muss 2-30 Zeichen lang sein.', color=discord.Color.red())
            await interaction.response.send_message(embed=embed, ephemeral=True)
            return

        try:
            conn = get_db()
            cursor = conn.cursor()
            cursor.execute('BEGIN IMMEDIATE')

            cursor.execute(
                'SELECT * FROM discord_links WHERE discord_user_id = ? AND confirmed = TRUE',
                (user_id,)
            )
            existing = cursor.fetchone()
            if existing:
                conn.close()
                embed = discord.Embed(
                    title='Bereits verknüpft',
                    description=f'Du bist bereits mit **{existing["website_username"]}** verknüpft.',
                    color=discord.Color.orange()
                )
                await interaction.response.send_message(embed=embed, ephemeral=True)
                return

            cursor.execute(
                'DELETE FROM discord_links WHERE website_username = ? AND confirmed = FALSE',
                (clean_username,)
            )
            expires_at = datetime.now() + timedelta(hours=24)
            cursor.execute(
                'INSERT INTO discord_links (code, website_username, discord_username, discord_user_id, confirmed, expires_at) VALUES (?, ?, ?, ?, FALSE, ?)',
                (f'LINK_{user_id}_{int(time.time())}', clean_username, str(interaction.user), user_id, expires_at)
            )
            conn.commit()
            conn.close()

            embed = discord.Embed(
                title='Verknuepfung angefordert!',
                description=(
                    f'Die Verknuepfung mit **{clean_username}** wurde angefordert.\n\n'
                    f'**Discord:** {interaction.user}\n'
                    f'**Website:** {clean_username}\n\n'
                    f'Gehe auf die Website und bestaetige die Verknuepfung mit deinem Code.'
                ),
                color=discord.Color.orange()
            )
            await interaction.response.send_message(embed=embed, ephemeral=True)

        except Exception as e:
            logger.error(f'Verify-link error: {e}')
            embed = discord.Embed(title='Fehler', description=str(e)[:200], color=discord.Color.red())
            await interaction.response.send_message(embed=embed, ephemeral=True)

    @app_commands.command(name='verify-unlink', description='Löse die Verknüpfung mit deinem Website-Account')
    async def cmd_verify_unlink(self, interaction: discord.Interaction):
        guild = interaction.guild
        if guild is None:
            await interaction.response.send_message('Das Aufheben der Verknüpfung ist nur auf einem Server möglich.', ephemeral=True)
            return
        user_id = str(interaction.user.id)

        try:
            conn = get_db()
            cursor = conn.cursor()
            cursor.execute(
                'SELECT * FROM discord_links WHERE discord_user_id = ? AND confirmed = TRUE',
                (user_id,)
            )
            row = cursor.fetchone()
            conn.close()
            if not row:
                embed = discord.Embed(title='Nicht verknüpft', description='Du bist mit keinem Website-Account verknüpft.', color=discord.Color.orange())
                await interaction.response.send_message(embed=embed, ephemeral=True)
                return

            website_username = row['website_username']
            role = discord.utils.get(guild.roles, name=VERIFIED_ROLE_NAME)
            role_removed = False
            if role and role in getattr(interaction.user, 'roles', ()):
                bot_member = guild.me
                if bot_member is None or not bot_member.guild_permissions.manage_roles or not role.is_assignable():
                    await interaction.response.send_message('Der Bot kann die Verified-Rolle nicht entfernen. Verknüpfung bleibt bestehen.', ephemeral=True)
                    return
                try:
                    await interaction.user.remove_roles(role)
                    role_removed = True
                except Exception:
                    logger.exception('Verified-Rolle konnte beim Aufheben der Verknüpfung nicht entfernt werden.')
                    await interaction.response.send_message('Die Verified-Rolle konnte nicht entfernt werden. Verknüpfung bleibt bestehen.', ephemeral=True)
                    return

            conn = get_db()
            try:
                cursor = conn.cursor()
                cursor.execute('BEGIN IMMEDIATE')
                cursor.execute(
                    'DELETE FROM discord_links WHERE discord_user_id = ? AND confirmed = TRUE',
                    (user_id,),
                )
                if cursor.rowcount == 0:
                    conn.rollback()
                    raise RuntimeError('Verknüpfung wurde zwischenzeitlich geändert.')
                conn.commit()
            except Exception:
                conn.rollback()
                if role_removed:
                    try:
                        await interaction.user.add_roles(role, reason='Datenbankfehler beim Aufheben der Verknüpfung')
                    except Exception:
                        logger.exception('Verified-Rolle konnte nach fehlgeschlagenem Unlink nicht wiederhergestellt werden.')
                raise
            finally:
                conn.close()

            embed = discord.Embed(
                title='Verknüpfung gelöst',
                description=f'Die Verknüpfung mit **{website_username}** wurde gelöst.',
                color=discord.Color.green()
            )
            await interaction.response.send_message(embed=embed, ephemeral=True)

        except Exception:
            logger.exception('Unlink transaction failed')
            embed = discord.Embed(title='Fehler', description='Die Verknüpfung konnte nicht aufgehoben werden. Bitte versuche es später erneut.', color=discord.Color.red())
            await interaction.response.send_message(embed=embed, ephemeral=True)

    @app_commands.command(name='verify-check', description='Prüfe ob ein User verifiziert ist')
    @app_commands.describe(user='Discord-User zum Prüfen')
    async def cmd_verify_check(self, interaction: discord.Interaction, user: discord.Member = None):
        target = user or interaction.user
        is_self = target.id == interaction.user.id
        if not is_self:
            guild = interaction.guild
            permissions = getattr(interaction.user, 'guild_permissions', None)
            is_manager = bool(getattr(permissions, 'manage_guild', False))
            is_server_owner = bool(guild and interaction.user.id == guild.owner_id)
            if not (is_manager or is_server_owner):
                await interaction.response.send_message(
                    'Nur Server-Manager dürfen den Verifizierungsstatus anderer Mitglieder prüfen.',
                    ephemeral=True,
                )
                return
        user_id = str(target.id)

        try:
            conn = get_db()
            cursor = conn.cursor()
            cursor.execute(
                'SELECT * FROM discord_links WHERE discord_user_id = ? AND confirmed = TRUE',
                (user_id,)
            )
            row = cursor.fetchone()
            conn.close()

            if row:
                account_detail = f'**Website-Account:** {row["website_username"]}\n' if is_self else ''
                embed = discord.Embed(
                    title=f'{target.display_name} ist verifiziert',
                    description=(
                        f'{account_detail}'
                        f'**Seit:** {row["created_at"][:10] if row["created_at"] else "?"}'
                    ),
                    color=discord.Color.green()
                )
            else:
                embed = discord.Embed(
                    title=f'{target.display_name} ist nicht verifiziert',
                    description='Dieser User hat noch keine Website-Verknüpfung.',
                    color=discord.Color.greyple()
                )
            await interaction.response.send_message(embed=embed, ephemeral=True)

        except Exception as e:
            logger.error(f'Check error: {e}')
            embed = discord.Embed(title='Fehler', description=str(e)[:200], color=discord.Color.red())
            await interaction.response.send_message(embed=embed, ephemeral=True)


async def setup(bot: commands.Bot):
    await bot.add_cog(VerifyCog(bot))
