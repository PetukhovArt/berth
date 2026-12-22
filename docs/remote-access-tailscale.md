# Remote access from a phone via Tailscale

The desktop app can serve its web UI to a phone over the network. The daemon and its sessions stay on
the PC; the phone opens them in a browser tab, in a layout of its own (see [Working from the phone](#working-from-the-phone)).

A device with full access can type into every session, run commands and read files in your worktrees.
Tailscale encrypts traffic between your devices even when the browser uses HTTP. Never expose the
Berth port to the internet.

## One-time setup

### On the PC (the machine running the desktop app)

1. Install Tailscale and log in:
   - Windows: `winget install tailscale.tailscale`, then `tailscale login`
     (opens a browser page to authenticate).
   - Other platforms: see https://tailscale.com/download

### On the phone

1. Install the Tailscale app (App Store / Google Play).
2. Log in with the same account and turn the VPN on.

## Connecting

In the desktop app, open Settings > Remote access:

1. Turn `Remote access` on.
2. Set `Listen on` to `Tailscale`. The server then listens only on this machine's `100.x` tailnet
   address. `Local network (LAN)` listens on every interface instead, for a phone on the same Wi-Fi;
   `This machine only (localhost)` is the default.
3. `Port` is 4477 unless you change it.

For HTTPS (needed by a phone browser for the microphone and Web Push), set `Listen on` to `Tailscale (HTTPS)`
instead. The server then stays on localhost and Berth runs `tailscale serve --bg --https=443
http://127.0.0.1:<port>`; the pairing link is `https://<machine>.<tailnet>.ts.net/?token=...`. HTTPS and
Serve must be enabled for the tailnet (first run prints a link to do it, shown in the panel as an
error). Berth runs `tailscale serve --https=443 off` when the server stops.

Debug builds use HTTPS port 8443 and a separate browser cookie so they can run alongside the
installed app. Open `https://<machine>.<tailnet>.ts.net:8443/` for Dev and approve it separately.

### Connect by address

1. On the phone, open an address from `Addresses` in the desktop app and tap `Request access`.
2. Compare the code on the phone with the code in the desktop prompt. The request expires after two minutes.
3. If you made the request and the codes match, select `Allow full access`. Otherwise select `Deny`.

The phone opens Berth automatically. Each approved browser gets a separate entry under `Paired devices`.
Bookmark the plain address. The browser keeps an access cookie for up to 30 days. If you clear cookies
or switch browsers, request access again.

You can still scan the QR code or open the pairing link directly. Keep the link private because it
grants access without a desktop prompt. `Regenerate token` creates a new link and disconnects every
paired device. On a headless `berth-server`, use the link or QR code in the server log.

### A token per device

`Paired devices` in the same panel gives each device a token of its own. Type a device name, pick
`Read only` or `Full access` and press `Add device`: the panel shows that device's pairing link once,
to open on the new device. A read-only device sees the sessions but cannot type into them or answer a
prompt. The list shows every device with its access, including the links made by
[sharing one Session](#sharing-one-session-with-a-colleague) as `One Session, read only`, and `Revoke`
locks one device out without touching the others.

### Moving between networks

If the WebSocket connection drops, Berth tries to reconnect at the same address without reloading
the page. When multiple addresses are available, Berth checks for a preferred route every 15 seconds,
in order of local network, Tailscale and public HTTPS. It waits to switch addresses while the composer
contains text or attachments. If the current address stays unreachable, copy your draft before
opening another address.

## Add Berth to the iPhone Home Screen

Open the computer’s Tailscale HTTPS address in Safari. Use the plain address without a pairing token.
Tap Share, choose Add to Home Screen, turn on Open as Web App if offered, and tap Add.
Open Berth from its icon. If it asks for access, compare the code and approve the request on the computer.
Keep Tailscale connected and Berth running on the computer. The app needs a live connection.

## Working from the phone

Tap the menu button at the top left or swipe right from the left edge to open the drawer.
Tap the list name at the top to switch between sessions, [Inbox](getting-started.md#4-answer-from-the-inbox),
projects, merge requests, reviews and available tasks. Select an item to open it on the main screen.
Use the bottom row to open Settings, search sessions or start a new one.
Tap outside the drawer or swipe left to close it. The list keeps its scroll position.
Select a session to return to chat. The default `Active and waiting` view includes open tabs.
Tap the filter button at the top right of the drawer to adjust the list. Berth automatically restores the
current view's quick filters after a page refresh. Choose `Save as view` to reuse a named set of
filters after switching views.

When creating a chat on this computer, a browser with full access can select a Claude profile
configured on the desktop. Archived profiles and profiles restricted to a different Git origin
stay hidden. Set up accounts and sign in on the computer.

In chat, use the top-right menu to switch views. Tap the input to show model and effort controls.
Enter inserts a line break. Tap the up arrow to send. Berth stores unsent text in the
browser tab's session storage so it survives a refresh at the same address. Reattach files after
a refresh. To adjust text without changing desktop sizes, go to Settings > Appearance and use
`Phone interface font size` and `Phone chat text size`.

Tap the microphone to dictate. Tap stop to put the transcript into your draft or the cross to discard it.
Tap the waveform for hands-free mode. Berth listens, a pause
sends your turn, the agent's reply is read aloud without its code, and it listens again until you press
`End voice`. Voice uses the speech recognition of the phone's browser, so it works only where the
browser offers it, and the browser asks for the microphone only over HTTPS.

## Notifications on the phone

With `Tailscale (HTTPS)`, open Berth on the phone, go to Settings, Remote access, and press `Enable notifications`. The browser asks for permission and Berth stores the subscription. From then on, when an Agent is waiting for you or has finished while the desktop app is not focused, the phone gets a push. A permission request shows `Allow` and `Deny` buttons in the notification where the phone supports notification actions (Chrome on Android); the answer goes back through the paired device and is typed into the Agent. A read-only device cannot answer. On iOS the web client must be added to the home screen first, and the notification only opens Berth.

The push keys live in the same keychain as the pairing tokens, under the entry `web-push`.

## Sharing one Session with a colleague

A colleague can watch one Agent without getting access to anything else. With remote access on, open
the Session in the desktop app and press the share button in its header (the broadcast icon), then
`Share and copy link`. Send the copied link. Whoever opens it in a browser sees that Session's chat,
its tool calls grouped together and the names of the files changed in its Worktree, updated every few
seconds. They cannot type, answer a permission prompt, see other Sessions or open settings: the server
answers that link with this one Session and refuses everything else.

The shared part is the conversation, not the code, so the link carries no diffs unless you ask for
them. Tick `Include diffs` in the same popover and the colleague can click a changed file and read its
diff, read only. Untick it and the server stops answering diff requests for that link at once. The
choice is stored with the shared Session, so it survives a restart of the app.

Sharing is off for every Session until you turn it on, and the link keeps working until you press
`Stop sharing` in the same place, or revoke the device named after the Session in Settings > Remote
access. The colleague needs to reach the server the same way a phone does, so on Tailscale they must
be in your tailnet (or use `Local network (LAN)` on a trusted network).

## Troubleshooting

- The panel says this computer has no Tailscale address: Tailscale is not running or not logged in on
  the PC. Install it and sign in, or switch to `Local network (LAN)` if the phone is on the same Wi-Fi.
- The page doesn't load on the phone: check that the VPN is on on the phone and that `tailscale status`
  on the PC shows both devices. On Windows, allow the app through the firewall if a prompt appears.
- The phone shows a page asking for the pairing link: open the link or scan the QR code again; a device
  that tries a wrong token five times in a minute is blocked for up to a minute.

## Limits

- The PC must be awake and the desktop app running: the app serves the phone, and the sessions live in
  the daemon's PTYs on the PC. Disable sleep in the power settings if you rely on this.
- For a machine without a desktop session, the `docker` image runs `berth-server`, the same web UI
  without a window; its pairing link and QR code are in the server log
  (`docker compose -f docker/compose.yaml logs berth`). Set `BERTH_PUBLIC_URL` to the address the phone
  reaches, such as `http://<pc address>:4477`, so the link and the QR code carry it; `berth-server
  --public-url` does the same.
