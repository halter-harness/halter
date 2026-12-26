# Batch checklist

Steps every batch on a rented server shares, in order. A batch is one `scripts/run-batch.sh`
start, and it ends by uploading its jobs to Harbor Hub and deleting its server. Each step says
what to run and what a good result looks like. Stop at the first step that does not match.

## Rules

These hold for every batch, and the steps below follow them.

- A batch is called healthy only from the full output of the health command in step 8, over
  every job. A check of some jobs, or of a log's last lines, is reported as partial and names
  what it left out.
- Nothing is started by hand beside a running batch. Stop the batch first, as in step 10, fix,
  then run again one job at a time. A fix that can't wait is written as a script, read back in
  full, and run on the stopped batch.
- A problem that happens a second time gets a fix in the repo or a decision from the owner,
  never another recovery by hand. Each run's notes list the problems that repeated from earlier
  runs.
- A smoke batch runs before every long batch, every time, as in step 6. Only the owner can
  decide to skip it, and the run's notes say so.
- A long batch starts when the owner can watch its first hour. The batch's own watch stops it
  only after two bad checks 10 minutes apart, and only for lost trials or trials the eval tool
  can't count, so a person still checks the first hour.

## Before the server

1. The plan of every experiment in the batch is merged, and the start command is written down
   in full: `scripts/run-batch.sh --hours N experiments/A [more]`, where N is about 1.5 times the
   batch's expected hours, so a hung batch ends and deletes its server soon after. The server is
   ordered only after this, since it is billed by the hour.
2. The batch starts and ends outside the model host's peak hours. DeepSeek's peak is 01:00 to
   04:00 and 06:00 to 10:00 UTC, Monday to Friday. Weekends have none.
3. The model key's balance covers the batch's expected spend, from its plans' notes. Write the
   balance and the expected spend down: no code stops a batch at its plans' `cost_cap_usd`, which
   is priced at peak rates, so step 9 is the check, and an empty balance is the hard stop.
   For a Claude key, its workspace's monthly spending limit has to leave room for the spend too.

## Setting up

4. `scripts/server-setup.sh` ends with `Server ready.`
5. `docker network create pool-check && docker network inspect pool-check --format
   '{{(index .IPAM.Config 0).Subnet}}' && docker network rm pool-check` prints a subnet in
   `10.200.` Docker then has room for about 1,000 sandbox networks.

## Smoke batch first

6. Before a long batch, run a short one with the same setup: 2 tries of a few tasks, from its own
   merged plan. A failed key, a missing image or a refused network then costs cents, not hours.
7. While it runs, run the health command of step 8 every 5 minutes, since a short batch can end
   and delete its server within 15. Its last check before the end says `healthy:`, and its jobs
   are on Harbor Hub. The long batch then gets a new server, from step 4.

## While it runs

8. The batch watches itself: every 10 minutes it counts the running job, and it stops and ends
   itself when two checks in a row find two or more of the job's trials, and more than 1 in 10,
   lost or not countable. See its checks with `journalctl -u halter-watch -n 40 --no-pager`. A person still
   checks: fifteen minutes after the start, then every hour, run
   `cd /root/halter/python && uv run python -m halter_harness.batch_health /root/halter/jobs`.
   The batch is healthy only when this ends with `healthy:`. A `PROBLEM` line names the job and
   the error to look at: go to step 10.
9. Each hour, check the model key's balance. If the spend since step 3 is well ahead of the
   share of trials finished, such as half the expected spend with a quarter of the trials done,
   go to step 10.
10. Never run a job by hand beside the batch: a second job doubles the sandboxes, which can run
    out of Docker networks, and the two can write the same job folder. To act on a problem, first
    stop the batch and its sandboxes the way the deadline timer does:
    `systemctl stop halter-batch; docker ps --quiet | xargs --no-run-if-empty docker kill`.
    A stopped batch runs no more jobs and never ends itself, so decide then:
    - End it now, keeping what ran:
      `cd /root/halter/python && (set -a && . /root/.config/halter/server.env && set +a && keys=(--secret-settings /root/.config/halter/model.env) && if [ -s /root/.config/halter/judge.env ]; then keys+=(--secret-settings /root/.config/halter/judge.env); fi && exec flock --nonblock /root/halter/job-files/batch-ending.lock .venv/bin/halter-end-batch "${keys[@]}" /root/halter/jobs)`.
      It searches for the same keys as the batch's own end: the arms' and, for a confirm, the
      judge's. It takes the lock the watch and the deadline take to end the batch, so it fails
      at once, changing nothing, when one of them is ending it already: then wait for that end.
    - Or run a job's lost trials again, with only that job's own resume line from
      `/root/halter/job-files/batch-commands.txt`, never other error classes, since retrying a
      graded fail changes the result:
      `cd /root/halter/python && (set -a && . /root/.config/halter/model.env && set +a && uv run <that resume line>)`.
      Run the jobs not yet started the same way, one at a time, with their run line and then their
      resume line. Then end the batch as above.

## After it ends

11. While the server lives, `journalctl -u halter-batch -u halter-deadline -n 10 --no-pager`
    shows how it ended, and `journalctl -u halter-watch -n 40 --no-pager` shows it when the watch
    ended it, since the watch keeps logging its checks every 10 minutes. Once it is gone, the cloud's console no longer lists it and Harbor Hub
    lists every job. `jobs uploaded, server ... deleted` is the good line. An
    `unfinished, not uploaded:` line after it names trials lost with the server. `server kept:`
    names why the server is still billing: fix that, then end the batch as in step 10.
12. If the output shows `key replaced with <key>` or `server kept: a key or a link is in`, a
    model printed its key into a job file. Make a new key at the model host, and delete the old
    one once no other batch uses it.
