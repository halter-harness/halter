"""Pick a plan's tasks from its split file."""

from made_up_experiment import digest_of, split_document

from halter_harness.planned_tasks import PlannedTask, planned_tasks


def test_the_split_gives_its_tasks_in_the_files_order() -> None:
    tasks = planned_tasks(split_document(), "dev", None)
    assert [(task.benchmark, task.name) for task in tasks] == [
        ("bench-a", "a1"),
        ("bench-a", "a2"),
        ("bench-a", "a3"),
        ("bench-b", "b1"),
        ("bench-b", "b2"),
    ]
    assert tasks[0] == PlannedTask("bench-a", "a1", digest_of("a1"), "proj-1")


def test_the_held_out_split_gives_only_its_own_tasks() -> None:
    tasks = planned_tasks(split_document(), "held-out", None)
    assert [task.name for task in tasks] == ["a4"]


def test_a_count_per_benchmark_takes_the_first_tasks_of_each() -> None:
    tasks = planned_tasks(split_document(), "dev", 2)
    assert [task.name for task in tasks] == ["a1", "a2", "b1", "b2"]
    assert [task.name for task in planned_tasks(split_document(), "dev", 1)] == ["a1", "b1"]


def test_a_large_count_per_benchmark_still_stops_at_the_count() -> None:
    split = split_document()
    task = split["tasks"][0]
    split["tasks"] = [{**task, "name": f"t{n}", "digest": digest_of(f"t{n}")} for n in range(301)]
    assert len(planned_tasks(split, "dev", 300)) == 300
