# Batch checklist

Steps every batch on a rented server shares, in order. A batch is one `scripts/run-batch.sh`
start, and it ends by uploading its jobs to Harbor Hub and deleting its server. Each step says
what to run and what a good result looks like. Stop at the first step that does not match.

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

8. Fifteen minutes after the start, then every hour, run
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
      `cd /root/halter/python && (set -a && . /root/.config/halter/server.env && set +a && keys=(--secret-settings /root/.config/halter/model.env) && if [ -s /root/.config/halter/judge.env ]; then keys+=(--secret-settings /root/.config/halter/judge.env); fi && exec .venv/bin/halter-end-batch "${keys[@]}" /root/halter/jobs)`.
      It searches for the same keys as the batch's own end: the arms' and, for a confirm, the
      judge's.
    - Or run a job's lost trials again, with only that job's own resume line from
      `/root/halter/job-files/batch-commands.txt`, never other error classes, since retrying a
      graded fail changes the result:
      `cd /root/halter/python && (set -a && . /root/.config/halter/model.env && set +a && uv run <that resume line>)`.
      Run the jobs not yet started the same way, one at a time, with their run line and then their
      resume line. Then end the batch as above.

## After it ends

11. While the server lives, `journalctl -u halter-batch -u halter-deadline -n 10 --no-pager`
    shows how it ended. Once it is gone, the cloud's console no longer lists it and Harbor Hub
    lists every job. `jobs uploaded, server ... deleted` is the good line. An
    `unfinished, not uploaded:` line after it names trials lost with the server. `server kept:`
    names why the server is still billing: fix that, then end the batch as in step 10.
12. If the output shows `key replaced with <key>` or `server kept: a key or a link is in`, a
    model printed its key into a job file. Make a new key at the model host, and delete the old
    one once no other batch uses it.
