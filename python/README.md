# halter-harness (Python)

The Python side of [Halter](https://github.com/halter-harness/halter): the Harbor adapter and the eval tools. The harness itself is a Rust binary; this package never runs it in-process.

It holds:

- `harbor_agent.py`: `HalterAgent`, which Harbor runs as `-a halter_harness.harbor_agent:HalterAgent`. The job files in `harbor/` show its settings. `HalterBaseline` and `HalterCandidate` are the same adapter under the names of a comparison's two arms.
- `draw_tasks.py`: `halter-draw-tasks <tasks folder> <seed>`, which prints a dataset's tasks without a GPU in a fixed random order.
- `check_experiments.py`: `halter-check-experiments`, which CI runs on `experiments/`.
