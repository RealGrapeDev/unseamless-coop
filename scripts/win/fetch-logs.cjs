'use strict';
// Download the session logs the launchers posted to the group's Discord log channel.
//
//   node scripts/win/fetch-logs.cjs [--all]
//
// Reads two private files (git-ignored):
//   dist/discord-webhook.txt    the channel's webhook link (the launchers post through it; asked
//                               here only for its channel id)
//   dist/discord-bot-token.txt  the reading bot's token (View Channel + Read Message History on that
//                               channel; the Message Content intent switched on)
// and saves every attachment it has not fetched before into dist/session-logs/<date>_<who>_<id>/,
// unpacked, with the message text next to it. Prints one line per new session.
// --all re-lists everything it has (still downloading only what is new).
//
// Nothing raw is unpacked into dist/session-logs/<session>/ (docs/plans/2026-12-04/03-log-privacy.md):
// an attachment is downloaded into dist/session-logs/.incoming/<message id>_<attachment id>/, unpacked
// there, and its logs are passed through the release tool's privacy scrub into the session folder
// (unseamless_release scrub <raw> --out <session folder> --no-tag-map). So a session folder only ever
// holds scrubbed files, also for an upload from a launcher that did not scrub (an old build): its ids
// and old tags become the same keyed tags the host's log shows. The line printed under each "new:"
// line is the tool's own count of what the upload still held when it arrived: all zeros means the
// sender's PC had already cleaned it. When the tool is not built or the scrub fails, the download is
// kept under .incoming, nothing is unpacked into session-logs, and the next run tries again.
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const root = path.resolve(__dirname, '..', '..');
const dist = path.join(root, 'dist');
const firstLine = (file) => {
  const text = fs.readFileSync(path.join(dist, file), 'utf8');
  return text.split(/\r?\n/).map((l) => l.trim()).find((l) => l) || '';
};

async function main() {
  const all = process.argv.includes('--all');
  const webhook = firstLine('discord-webhook.txt');
  const token = firstLine('discord-bot-token.txt');
  if (!/^https:\/\/(discord|discordapp)\.com\/api\/webhooks\/\d+\/[\w-]+$/.test(webhook)) throw new Error('dist/discord-webhook.txt does not hold a webhook link');
  if (!token) throw new Error('dist/discord-bot-token.txt is empty');

  // The webhook tells which channel it posts to (no login needed for that).
  const hook = await (await fetch(webhook)).json();
  if (!hook.channel_id) throw new Error('the webhook link did not answer with a channel');
  const api = 'https://discord.com/api/v10';
  const headers = { Authorization: `Bot ${token}`, 'User-Agent': 'unseamless-coop-log-fetcher (local)' };

  const out = path.join(dist, 'session-logs');
  fs.mkdirSync(out, { recursive: true });
  const seenFile = path.join(out, 'fetched.json');
  const seen = new Set(fs.existsSync(seenFile) ? JSON.parse(fs.readFileSync(seenFile, 'utf8')) : []);

  // Newest first, up to 200 messages back.
  let messages = [];
  let before = '';
  for (let page = 0; page < 2; page++) {
    const res = await fetch(`${api}/channels/${hook.channel_id}/messages?limit=100${before}`, { headers });
    if (res.status === 401) throw new Error('Discord refused the bot token (401): check dist/discord-bot-token.txt');
    if (res.status === 403) throw new Error('the bot cannot read the log channel (403): give it View Channel and Read Message History there');
    if (!res.ok) throw new Error(`Discord answered HTTP ${res.status}`);
    const batch = await res.json();
    messages = messages.concat(batch);
    if (batch.length < 100) break;
    before = `&before=${batch[batch.length - 1].id}`;
  }

  // The release tool that scrubs what arrived: the publish build's, else the plain release build's.
  const tool = [['target', 'publish'], ['target']]
    .map((folders) => path.join(root, ...folders, 'x86_64-pc-windows-msvc', 'release', 'unseamless_release.exe'))
    .find((p) => fs.existsSync(p));
  const incomingRoot = path.join(out, '.incoming');

  let fresh = 0;
  let held = 0;
  let noAttachments = 0;
  for (const m of messages.reverse()) {
    if (!m.attachments || m.attachments.length === 0) {
      if (m.webhook_id && !m.content) noAttachments++;
      continue;
    }
    for (const a of m.attachments) {
      const key = `${m.id}/${a.id}`;
      if (seen.has(key)) continue;
      const who = (m.content.match(/\*\*(.+?)\*\*/) || [, 'unknown'])[1].replace(/[^\w -]/g, '').trim().replace(/ +/g, '-');
      // One folder per message, as before; a message with several attachments gets one per attachment.
      const base = `${m.timestamp.slice(0, 19).replace(/[:T]/g, '-')}_${who}_${m.id}`;
      const dir = path.join(out, m.attachments.length > 1 ? `${base}_${a.id}` : base);

      // 1. The download, outside the session folders (it replaces what an earlier run left there).
      const incoming = path.join(incomingRoot, `${m.id}_${a.id}`);
      fs.mkdirSync(incoming, { recursive: true });
      const file = path.join(incoming, a.filename.replace(/[^\w.-]/g, '_'));
      const bytes = Buffer.from(await (await fetch(a.url)).arrayBuffer());
      fs.writeFileSync(file, bytes);

      // 2. Without the tool nothing is unpacked: the download waits for the next run.
      if (!tool) {
        held++;
        console.log(`held: ${key} (unseamless_release.exe is not built)`);
        continue;
      }

      // 3. Unpack beside the download, scrub into the session folder. The key is not in fetched.json,
      //    so a session folder that exists can only be what an earlier failed try left.
      const raw = path.join(incoming, 'raw');
      fs.rmSync(raw, { recursive: true, force: true });
      fs.mkdirSync(raw);
      fs.rmSync(dir, { recursive: true, force: true });
      let totals = '';
      try {
        if (file.endsWith('.zip')) execFileSync('C:\\Windows\\System32\\tar.exe', ['-x', '-f', file, '-C', raw]);
        else fs.copyFileSync(file, path.join(raw, path.basename(file)));
        const printed = execFileSync(tool, ['scrub', raw, '--out', dir, '--no-tag-map'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
        totals = printed.split(/\r?\n/).find((l) => l.startsWith('scrub: ') && l.includes(' file(s), ')) || '';
      } catch (e) {
        fs.rmSync(dir, { recursive: true, force: true });
        fs.rmSync(raw, { recursive: true, force: true });
        held++;
        console.log(`held: ${key} (the scrub failed)`);
        continue;
      }
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(path.join(dir, 'message.txt'), `${m.timestamp}\n${m.content}\n`);
      fs.rmSync(incoming, { recursive: true, force: true });
      seen.add(key);
      fresh++;
      console.log(`new: ${path.relative(root, dir)}  ${m.content}`);
      if (totals) console.log(`  ${totals}`);
    }
  }
  fs.writeFileSync(seenFile, JSON.stringify([...seen], null, 1));
  if (noAttachments) console.log(`note: ${noAttachments} log message(s) came through without attachments: switch on the bot's Message Content intent`);
  console.log(fresh ? `${fresh} new session log(s) saved under ${path.relative(root, out)}` : 'no new session logs');
  if (held) console.log(`${held} download(s) held under ${path.relative(root, incomingRoot)} (not unpacked; the next run tries again)`);
  if (all) for (const d of fs.readdirSync(out).filter((n) => n !== 'fetched.json' && n !== '.incoming').sort()) console.log(`  ${d}`);
}

main().catch((e) => {
  console.error(`error: ${e.message}`);
  process.exit(1);
});
