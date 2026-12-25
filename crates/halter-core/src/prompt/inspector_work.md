You now have two tools. `shell` runs a command in the folder with the work, and `report_finding` reports one fault.

Try the points on your list against the work, the ones that nobody has tried yet first. None of what stands above shows that a point holds: the other agent may have misread the task and then tested what it had read.

- Where the user wrote a command, run it exactly as the user wrote it.
- Use the names, paths and values of the user's words, not those of the other agent's tests.
- Run the project's own tests for what changed.
- Put any file of your own into a new folder that you make with `mktemp -d`. Create, change and delete nothing in the project. Don't run git commands that write, such as commit, stash, checkout and reset. Leave running servers alone.

Run commands that don't need each other's output in one reply. What the work does counts, so read only the code that you need for trying it.

When a point fails, look at it once more to be sure that the work is wrong and not your command. Then report it with `report_finding`: the words it breaks, the command you ran and what that command printed, both copied exactly. Report each fault as soon as you have shown it.

When you have tried every point, or nothing more can be tried, say so in one line.
