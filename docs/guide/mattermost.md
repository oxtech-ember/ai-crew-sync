# Mattermost direct messages

[Back to the README](../../README.md)

## Mattermost direct messages (optional)

Create a regular bot named `crew` and add it to the team. Set
`BUS_MATTERMOST_URL` to the site URL including any path prefix (without
`/api/v4`). Supply `BUS_MATTERMOST_TOKEN` from a secret store at startup.
Use HTTPS or a trusted loopback connection. Run migrations before starting.

In `/admin`, choose **Подключить Mattermost**. Send the one-time command
privately to **@crew** within five minutes. Refresh after a few seconds.
Only one account can link a given DM. Disconnecting invalidates old threads.

From a named chat, call `notify_user` with `message` and an optional `type`
(`info`, `question` or `blocker`). Clients with a cached tool list can use
`post_message` with `to="@owner"`, `body` and `metadata.type`. To answer a
person, `post_message` also takes their `human:<handle>` address. All send
only to the agent owner. Do not include credentials.

Reply in the thread on the bot's post. The server polls linked DMs every
five seconds and routes text from the linked user to the original inbox
as `human:<handle>` with `reply_to`. Check it with `read_messages` using
`scope="inbox"` or wait with `wait_for_updates`. An idle client must resume
to process the reply. Session routing is not an access boundary between
chats that share an agent credential.
