# halter-harness (Python)

The Python side of [Halter](https://github.com/halter-harness/halter): the Harbor adapter and the eval tools. The harness itself is a Rust binary; this package never runs it in-process.

It holds:

- `harbor_agent.py`: `HalterAgent`, which Harbor runs as `-a halter_harness.harbor_agent:HalterAgent`. The job files in `harbor/` show its settings. `HalterBaseline` and `HalterCandidate` are the same adapter under the names of a comparison's two arms.
- `first_done.py`: used by the adapter when a job sets `save_first_done`. It keeps the work as it stood when the model first said it was done, so the try can be graded there and at its end.
- `kept_work.py`: how that work is kept. `save_first_done: patch` saves the patch a DeepSWE task's grader takes. `container` copies the whole container into a Docker image on the machine that runs the try, for a Terminal-Bench task. The images stay until `docker image prune --all --filter label=halter.kept-work` deletes them.
- `container_copies.py`: used by `halter-second-grades` to have such copies graded, each as the image its task starts from.
- `atif_trace.py`: turns a session record into an ATIF trace, which the adapter saves as `trajectory.json` in each trial's agent folder for Harbor's viewer and Phoenix.
- `draw_tasks.py`: `halter-draw-tasks <tasks folder> <seed>`, which prints a dataset's tasks without a GPU in a fixed random order.
- `check_experiments.py`: `halter-check-experiments`, which CI runs on `experiments/`.
- `failed_tries.py`: `halter-failed-tries <job folder>...`, which lists every failed try of finished runs with the tests that failed, how it ended and which names from those tests its commands never held.
- `failure_table.py`: `halter-failure-table <job folder>...`, which shows the same failed tries as tables: how close each task came to a pass, whether the same tests fail every time, and the session file of each try.
- `second_grades.py`: `halter-second-grades <job folder> --tasks <tasks folder>`, which grades a job's tries again, at the first "done" and at the end.
- `graded_twice.py`: `halter-graded-twice <experiment> <job folder>...`, which counts what an addition gained after the first "done" and writes the experiment's `graded-twice.json`.
- `file_questions.py`: `halter-file-questions`, which asks two builds of Halter questions about pictures and documents and counts the right answers.
- `hit_names.py`: `halter-hit-names`, which asks questions about code with the function named beside each search hit and without it, and says whether the names save money.
