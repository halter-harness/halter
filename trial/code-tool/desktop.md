Controls the desktop with JavaScript. Write several steps in one call: act, wait for the result and print what you need. Variables stay for the next call. There is no file, network or shell access, and nothing is async.

apps() lists installed and open apps. windows() lists open windows. open("name", ...files) starts an app and returns its window. win("part of a title or app name") returns an open window. clipboard() reads and clipboard("text") sets the clipboard. wait(seconds). print(...). screen() attaches a picture of the whole screen.

A window w has:
- w.look() returns the window as text, one row for each part. Rows you can act on start with a number. w.look("text" or /pattern/) returns only matching rows.
- w.click(target, {button, count, keys}), w.fill(target, "new value") replaces a field's content, w.type("text", target) types like a keyboard, w.key("ctrl+s", "enter") presses keys in order.
- w.menu("File", "Save") picks from the menu bar. w.scroll("down", 5, target). w.front() brings it to the front.
- w.hover(target) rests the pointer on a part. w.drag(from, to) drags one target to another.
- w.copy() copies what is selected and returns it as text. look() doesn't show the cells of a big sheet, so select them, for example with w.key("ctrl+a"), and use w.copy(). It replaces the clipboard.
- w.waitFor("text" or /pattern/, seconds) waits until the window shows it and returns the matching rows.
- w.picture() attaches a picture. Use it only for what look() doesn't show, such as a drawing.

A target is the exact name of a part ("Save"), a /pattern/ of its row, a row number from your last look(), or {x, y} in the last w.picture(). A name that fits several rows stops with a list of them.

After each call you also see what changed in the windows you used, so you need no extra look() to check. If a step fails, the code stops there and says why. Steps before it did happen.

Example:
const w = open("LibreOffice Calc", "/home/user/work/plan.ods");
w.waitFor("Sheet");
print(w.look("status"));
w.fill("Name Box", "B4"); w.key("enter"); w.type("confirmed"); w.key("enter", "ctrl+s");
