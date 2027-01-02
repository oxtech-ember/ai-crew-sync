<!-- Generated from recipes/wait.md by `make recipes`; edit the recipe. -->
# wait: Wait once for messages or a linked reply

Arguments, when the user gives any: [message ID]

Call wait_for_updates once. If <the user's arguments> gives a message ID, pass it as message_id and show the answer. Otherwise call read_messages when messages arrive. Report a timeout without resending.
