//! The privacy policy (`/privacy`) and the legal notice (`/legal`, in English), filled in from the
//! operator settings (`OPERATOR_NAME`, `OPERATOR_CONTACT`, `OPERATOR_ADDRESS`, optional
//! `OPERATOR_PHONE`). The Impressum itself (arne.my/imprint) is injected by an overlay.

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn page() -> String {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let name = esc(&env("OPERATOR_NAME").unwrap_or_else(|| "the operator of this website".into()));
    let contact = env("OPERATOR_CONTACT").unwrap_or_else(|| "(contact not configured: set OPERATOR_CONTACT)".into());
    let contact_html = if contact.contains('@') && !contact.contains(' ') {
        format!("<a href=\"mailto:{0}\">{0}</a>", esc(&contact))
    } else if contact.starts_with("http") {
        format!("<a href=\"{0}\">{0}</a>", esc(&contact))
    } else {
        esc(&contact)
    };
    let address = env("OPERATOR_ADDRESS").map(|a| format!("<br>{}", esc(&a))).unwrap_or_default();
    let keep = std::env::var("DELETED_KEEP_DAYS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(super::DELETED_KEEP_DAYS);
    let session_days = super::SESSION_DAYS;
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Privacy - LiveReplay</title><link rel="icon" type="image/png" href="/favicon.png">
<style>
body {{ margin: 0; background: #1b1c1e; color: #ddd; font: 15px/1.55 system-ui, sans-serif; }}
main {{ max-width: 760px; margin: 0 auto; padding: 24px 16px 60px; }}
h1 {{ font-size: 26px; }} h2 {{ font-size: 18px; margin-top: 28px; color: #fff; }}
a {{ color: #8fd14f; }} code {{ background: #2a2c30; padding: 1px 5px; border-radius: 4px; }}
</style></head><body><main>
<p><a href="/">&larr; LiveReplay</a></p>
<h1>Privacy policy</h1>

<h2>Who is responsible</h2>
<p>This website is run by {name}.{address}<br>Contact for anything about your data: {contact_html}</p>

<h2>What is stored</h2>
<ul>
<li><b>Battles uploaded by players</b> with the LiveReplay desktop app, as they appear in World of Tanks replay files:
map, time, game mode, the tanks and how they moved and fought, and for every player in the battle their
<b>player name, clan tag, Wargaming account ID, team, tank and the full battle results</b> from the replay's
results (damage, kills, XP, credits and the other per-player statistics the game records).</li>
<li><b>The original replay file</b> of each uploaded battle, as the game wrote it (it also contains the battle chat and the
uploader's own detailed results). It is kept so that features can later show more of the battle; it is not shown or given
to anyone except the uploader, and is deleted with the battle.</li>
<li><b>Uploaders:</b> a random key created by the app (stored only as a hash) and the player names that key uploads for.
Uploading needs the player name proven with the Wargaming login; the server then also keeps that name's <b>Wargaming
account ID</b>, so nobody else can upload or delete battles as you. The login happens on Wargaming's own website: your password
never reaches this server, and the sign-in token Wargaming gives back is used once to check the account and then signed
out, never stored. Deleting your data removes this too.</li>
<li><b>Signing in on this website with Wargaming</b> (optional, to watch live battles without a viewing code): the
server keeps a sign-in record of your player name, server (e.g. EU) and Wargaming account ID, and a hash of a random
sign-in token, for {session_days} days or until you sign out. The token itself is kept only in your browser's local storage
and sent with the website's requests. As for the app, the login happens on Wargaming's site and no password or
Wargaming token is stored here. Signed in, you see your own live battles and the live uploads of players who list you
as a teammate in the same battle.</li>
<li><b>Live viewing codes:</b> stored only as a hash, with the key that made them and their expiry date. Expired codes are deleted.</li>
<li><b>Game data</b> (map pictures, 3D models, icons) uploaded by the app from the player's game files, with the hashed
keys of the apps that sent or confirmed each copy (so that the copy most apps agree on is shown). Votes expire after 120 days.</li>
</ul>

<h2>What is not stored</h2>
<p>No IP addresses or access logs, no cookies, no analytics or tracking, no passwords, no e-mail addresses.
To stop abuse (too many requests, mass uploads, guessing viewing codes), the server counts requests per network address
in memory only: the address is replaced by a salted hash that changes at every restart, never written to disk, and the
counts are forgotten after at most a day (legitimate interest, Art. 6(1)(f) GDPR, in keeping the service available).
The website loads nothing from other servers. Your browser keeps your display settings and the viewing codes you entered
in its local storage; codes are only sent to this server to show you the live battles they unlock. If you sign in
with Wargaming, the sign-in token is kept there too (no cookie); "Sign out" deletes it here and on the server.
A link to tomato.gg in a player's stats card leaves this site only when you click it.</p>

<h2>Why, and on what legal basis (GDPR)</h2>
<ul>
<li><b>Uploaders:</b> your consent (Art. 6(1)(a) GDPR). Uploading is off until you turn it on or upload a replay yourself.
You can withdraw consent at any time by deleting your data (below); this does not affect earlier processing.</li>
<li><b>Other players in an uploaded battle:</b> legitimate interest (Art. 6(1)(f) GDPR) in showing and analysing
World of Tanks battles, as the game itself shows these names and results to everyone in the battle and in replay files.
You can object at any time (below).</li>
<li><b>Signing in with Wargaming</b> (app or website): your consent (Art. 6(1)(a) GDPR), given by starting the
sign-in; withdraw it by signing out or deleting your data. The Wargaming login itself is Wargaming's service under
Wargaming's privacy policy; this site receives only your account ID and player name from it.</li>
</ul>
<p>Battles are public once they are over. While a battle is being played it is only visible with a viewing code
from the player who uploads it, to that player signed in with Wargaming, and to their teammates in the same battle
signed in with Wargaming.</p>

<h2>How long</h2>
<p>Battles are kept until the uploader deletes them or a removal request is handled. A battle its uploader deletes
disappears from the website at once and is erased {keep} days later; until then it is kept only so that a deletion made by
someone else with the uploader's player name can be undone (legitimate interest, Art. 6(1)(f) GDPR), and is not shown
or used otherwise. Removal requests handled by the operator are erased at once. Viewing codes are deleted when they expire
(at most 31 days) or are revoked. Website sign-ins are deleted when you sign out or after {session_days} days.</p>

<h2>Your rights</h2>
<p>You have the right to access, rectification, erasure, restriction of processing, data portability and to object
(Art. 15-21 GDPR), and to complain to a data protection supervisory authority.</p>
<ul>
<li><b>Uploaders:</b> in the LiveReplay app, Settings &gt; Server: <i>Download my server data</i> and <i>Delete all my data
on the server</i> (also gives the app a new upload key); single battles: <i>Show my battles on the server</i> &gt;
<i>Delete</i>, or right-click a replay &gt; <i>Delete from server</i>.</li>
<li><b>Players in someone else's upload:</b> write to {contact_html} with your player name and server (e.g. EU).
All battles containing your name are removed, usually within a few days and at the latest within one month.</li>
<li><b>Someone else uploads under your player name</b> (the app says the name "belongs to another uploader"): write to
{contact_html}; their uploads under your name are removed and the name is freed for you.</li>
</ul>

<h2>Recipients</h2>
<p>None. Data is stored on the server that hosts this website and is not shared or sold.</p>

<h2>The LiveReplay desktop app</h2>
<p>The app sends data to this server only when uploading is turned on (see above). To tell you about new versions and
install them, it asks GitHub (GitHub, Inc., USA) for the latest release a few times a day and downloads it from there;
GitHub receives your IP address for this (<a href="https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement">GitHub's privacy statement</a>).
You can turn this off in the app: Settings &gt; App &gt; <i>Tell me about new versions</i>. The links to GitHub on this
website (<i>Download the app</i>, <i>Licences</i>) contact GitHub only when you click them.</p>

<p style="margin-top:36px;color:#888">LiveReplay is a fan project and is not affiliated with or endorsed by Wargaming.
World of Tanks is a trademark of Wargaming.</p>
</main></body></html>"#
    )
}

/// Impressum (§ 5 DDG), in English like the rest of the site.
pub fn legal() -> String {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let name = env("OPERATOR_NAME").map(|n| esc(&n)).unwrap_or_else(|| "(name not configured: set OPERATOR_NAME)".into());
    let address = env("OPERATOR_ADDRESS")
        .map(|a| esc(&a).replace(", ", "<br>"))
        .unwrap_or_else(|| "(postal address not configured: set OPERATOR_ADDRESS)".into());
    let contact = env("OPERATOR_CONTACT").unwrap_or_else(|| "(contact not configured: set OPERATOR_CONTACT)".into());
    let contact_html = if contact.contains('@') && !contact.contains(' ') {
        format!("E-mail: <a href=\"mailto:{0}\">{0}</a>", esc(&contact))
    } else if contact.starts_with("http") {
        format!("Contact: <a href=\"{0}\">{0}</a>", esc(&contact))
    } else {
        format!("Contact: {}", esc(&contact))
    };
    let phone = env("OPERATOR_PHONE").map(|p| format!("<br>Phone: {}", esc(&p))).unwrap_or_default();
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Legal notice - LiveReplay</title><link rel="icon" type="image/png" href="/favicon.png">
<style>
body {{ margin: 0; background: #1b1c1e; color: #ddd; font: 15px/1.55 system-ui, sans-serif; }}
main {{ max-width: 760px; margin: 0 auto; padding: 24px 16px 60px; }}
h1 {{ font-size: 26px; }} h2 {{ font-size: 18px; margin-top: 28px; color: #fff; }}
a {{ color: #8fd14f; }}
</style></head><body><main>
<p><a href="/">&larr; LiveReplay</a></p>
<h1>Legal notice</h1>
<p style="color:#999">Information according to &sect; 5 DDG</p>

<h2>Operator</h2>
<p>{name}<br>{address}</p>

<h2>Contact</h2>
<p>{contact_html}{phone}</p>

<h2>Responsible for the content</h2>
<p>{name} (address above)</p>

<h2>Notes</h2>
<p>LiveReplay is a non-commercial fan project. It is not affiliated with or endorsed by Wargaming; World of Tanks is a
trademark of Wargaming. Battles on this website are uploaded by players; to have battles with your player name removed,
see the <a href="/privacy">privacy policy</a>. The source code is open:
<a href="https://github.com/Windows200000/LiveReplay">github.com/Windows200000/LiveReplay</a>.</p>
</main></body></html>"#
    )
}
