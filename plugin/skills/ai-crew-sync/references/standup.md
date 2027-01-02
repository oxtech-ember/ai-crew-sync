<!-- Generated from recipes/standup.md by `make recipes`; edit the recipe. -->
# standup: Summarize activity in a channel

Arguments, when the user gives any: channel

Call read_messages with scope set to <the user's arguments> and only_new=false. Ask for the channel if missing. Summarize progress and blockers with message IDs.
