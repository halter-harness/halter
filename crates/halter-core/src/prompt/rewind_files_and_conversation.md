The user took this session back to this point. The conversation that came after it is gone, and the files that Halter had changed since then are as they were here. Not everything is, though:

These background jobs were running at this point, and Halter has stopped them or they have ended since: {jobs}

These files stay as they are now, because someone else changed them too or they could not be put back: {left_alone}

These files stay as they are now, because they changed while a background job ran and Halter can't tell who changed them: {changed_beside_jobs}

No checkpoint holds these, so they may have changed: {not_tracked}

The git repository was not taken back: {repository}

{calls_without_checkpoint} ran after this point without a checkpoint, so anything changed then is still there.

These commands ran after this point, and what they did outside the workspace is still done: {outside}

These calls went to MCP servers after this point, and what they did outside the workspace is still done: {outside_calls}

{unwatched_commands} ran after this point with no sandbox, so what was done outside the workspace isn't known.

Look at a file again before you rely on what this conversation says about it.
