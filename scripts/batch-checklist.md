# Batch checklist

Steps every batch on a rented server shares, in order. A batch is one `scripts/run-batch.sh`
start. Each step says what to run and what a good result looks like. Stop at the first step that
does not match.

## Before the server

1. The plan of every experiment in the batch is merged, and the start command is written down
   in full. The server is ordered only after this, since it is billed by the hour.
2. The batch starts and ends outside the model host's peak hours. DeepSeek's peak is 01:00 to
   04:00 and 06:00 to 10:00 UTC, Monday to Friday. Weekends have none.
3. The model key's balance covers the plan's cost cap, with room for the smoke run.

## Setting up

4. `scripts/server-setup.sh` ends with `Server ready.`
5. `docker network create pool-check && docker network inspect pool-check --format
   '{{(index .IPAM.Config 0).Subnet}}' && docker network rm pool-check` prints a subnet in
   `10.200.` Docker then has room for about 1,000 sandbox networks.

## Smoke run first

6. Before a long batch, run a short one with the same setup: 2 tries of a few tasks, from its own
   merged plan. A failed key, a missing image or a refused network then costs cents, not hours.
   Like every batch, it uploads its jobs and deletes the server when it ends.
7. The smoke batch's last health check said `healthy:` (step 8), and its jobs reached Harbor
   Hub (step 11). Only then start the long batch.

## While it runs

8. Run the health command 15 minutes after the start, then every hour. A run is healthy only
   when it says `healthy:`. A `PROBLEM` line names the job and the error to look at.
9. Run nothing by hand beside the batch. `run-batch.sh` runs one job at a time. A second job
   started by hand doubles the sandboxes, and the two can run out of Docker networks or fight
   over the same job folder.
10. Fix a failed job on the server only with the batch stopped
    (`systemctl stop halter-batch`), and rerun its lost trials with
    `harbor job resume --job-path <job folder> --filter-error-type <error>`, one job at a time.

## After it ends

11. `journalctl -u halter-batch -n 5 --no-pager` shows `jobs uploaded, server ... deleted`. If it
    shows `server kept`, the line names why. The server keeps billing until that is fixed or the
    server is deleted by hand after the jobs are copied off.
12. If `key replaced with <key>` appears, a model printed its key into a job file. Make a new key
    at the model host and delete the old one once no other batch uses it.
