The user took this session back to this point. The conversation that came after it is gone, but the files were not put back.

These background jobs were running at this point, and Halter has stopped them or they have ended since: {jobs}

Halter changed these files after this point, and they still hold those changes: {changed}

These files changed after this point while a background job ran, and Halter can't tell who changed them: {changed_beside_jobs}

No checkpoint holds these, so they may have changed: {not_tracked}

The git repository was not taken back. This is how it had moved when the last call ended: {repository}

{calls_without_checkpoint} ran after this point without a checkpoint, so anything changed then is still there and isn't named here.

These commands ran after this point, and what they did outside the workspace is still done: {outside}

These calls went to MCP servers after this point, and what they did outside the workspace is still done: {outside_calls}

{unwatched_commands} ran after this point with no sandbox, so what was done outside the workspace isn't known.

Look at a file again before you rely on what this conversation says about it.
