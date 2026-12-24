# Notebooks

A notebook is a JSON file, so the model can read and edit it like any other. Two habits make that work much better: keep a plain Python copy, and run the notebook from the command line.

Install the tools in the project's environment. [The page on packages](package-managers.md) has the hosts.

```sh
uv pip install nbconvert ipykernel jupytext
```

## Edit the plain copy

`jupytext` writes the cells to a `.py` file, each under a `# %%` line. It is a small part of the size, since it has no outputs, and a change in it is easy to read in `/diff`.

```sh
export HOME="$TMPDIR"    # Jupyter wants to write in the home folder, which is read-only
jupytext --to py:percent report.ipynb    # makes report.py
jupytext --to ipynb --update report.py   # takes its changes back into the notebook
```

`--update` keeps the outputs of the cells that did not change.

## Run it

```sh
export HOME="$TMPDIR"
jupyter nbconvert --to notebook --execute --inplace report.ipynb
```

The outputs go into the notebook, and an error in a cell ends the command with its traceback. The kernel ends with the command, so each run starts from the first cell.

On macOS the kernel and `nbconvert` talk over local ports, which commands can't use until the project has `loopback = "open"`. They then reach every port on your machine. On Linux nothing has to be set.

## Look at a plot

The model can't see a plot inside the notebook file. Have the cell save it, with `plt.savefig("plot.png")`, and the model opens it with `view`.

## Tell the model

Put the two lines that take the changes back and run the notebook in a script, such as `scripts/notebook.sh`, and name it in your `AGENTS.md`:

```text
Edit report.py, never report.ipynb. Then run scripts/notebook.sh, which updates and runs the notebook.
```

Clear the outputs before you commit when they hold real data:

```sh
jupyter nbconvert --clear-output --inplace report.ipynb
```
