# Chats

One stable Chats Activity owns channels and direct messages. Selecting a room
changes chat state without creating an Activity. Disabling Chats disconnects
transport and removes UI/tools but keeps credentials and cached history.

## Product and agents

- Chats opens as one unique main tab. Each room retains its draft and scroll.
- The sidebar owns room navigation through `ChatNavigation.vue`: General,
  the current shared Project chat, the active room when different, and All
  chats. Chats remains in Go to and main tabs, but is not duplicated in Tools.
- The Chats heading collapses its rows with the saved `sidebarChatsCollapsed`
  setting. The unread count and new-chat control remain available when closed.
  Sidebar rail mode does not change this preference. Project names identify
  linked rooms; the channel name remains visible below them.
- The unread indicator counts conversations, including muted ones. Its dialog
  reads message previews without selecting rooms or updating read markers.
  Selection opens at the first unread message without switching the workspace
  or replacing the Editor document. Historical windows do not mark messages
  read until the user returns to the latest messages.
- Offline history and search remain available. Sending while disconnected
  errors immediately; it does not queue.
- Attachments verify size and SHA-256 before native open.
- Notifications default off; saved preferences remain in effect. They are
  opt-in, limited to DMs and direct mentions. Muting
  suppresses alerts, not unread state.
- Starting an agent creates and links the Activity before spawn. The room prompt
  is editable PTY input and is not submitted automatically.
- Public tools are `chat_rooms`, `chat_read`, `chat_search`, `chat_send`, and
  `chat_download`. Tool target resolution order: explicit `target` parameter,
  then linked room from Activity, then the user's active UI room. An agent
  without a link and without an explicit target sends to whatever room is open.
- Agent messages use RELAYMSG when OPER is granted; otherwise fall back to a
  visible `[label]` prefix in the message body.

## Shared Project chats

Local workspace paths are never channel identities. An explicit link on a
Team Project stores `chatChannel` and `chatEndpoint` in its graph properties.
All workspaces associated with that Project resolve the same channel. A
rename does not rename the channel. Links apply only to the configured server;
they are navigation metadata, not channel permissions.

`services/projectChats.js` loads Team Projects independently of Graph view
filters, caches details by source revision, and writes links with expected
source path and revision. Private and Workspace records cannot be substituted
for a shared Project with a duplicate id. No folder automatically creates a
channel. Setup explicitly links or creates a channel; it does not create a
Project or change the workspace association.

The directory includes linked channels that the user has not joined. Opening
one requests JOIN; afterward the existing native reconnect/history path keeps
it synchronized even while another workspace is active. Unread counts cover
joined channels and open DMs, not every Project in the team. Channel creation
and JOIN use the existing queued IRC commands; a returned target is not a
server registration receipt. If saving the Project link fails after the
channel request, the UI reports that partial result and retains the form.

## Authority

`src-tauri/src/chat/` owns IRCv3/Ergo transport, SASL, reconnect, history,
presence, validation, file transfer, SQLite cache, and tools.
`~/.mimir/chat.sqlite3` is the offline/read-state authority. Configuration is in
`~/.mimir/chat.json`; credentials use Keychain in macOS release builds.

The renderer chat service/store own current room, drafts, scroll, local search,
unread projections, and UI event reconciliation. Server deployment, backup,
and protocol operation are in `deploy/chat/README.md`.
