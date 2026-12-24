// How long a search through all process numbers takes, alone and beside others.
#include <errno.h>
#include <libproc.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static int by_kill(int pid) { return kill(pid, 0) == 0; }
static int by_group(int pid) { return getpgid(pid) >= 0 && kill(pid, 0) == 0; }
static int by_session(int pid) { return getsid(pid) >= 0 && kill(pid, 0) == 0; }
static int by_info(int pid) {
  struct proc_bsdshortinfo info;
  return proc_pidinfo(pid, PROC_PIDT_SHORTBSDINFO, 0, &info, sizeof info) > 0 && kill(pid, 0) == 0;
}
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e3 + t.tv_nsec / 1e6; }

int main(int argc, char **argv) {
  struct { const char *name; int (*f)(int); } ways[] = {{"kill", by_kill}, {"getpgid", by_group}, {"getsid", by_session}, {"pidinfo", by_info}};
  int beside[] = {1, 4, 10, 30};
  for (int w = 0; w < 4; w++)
    for (int b = 0; b < 4; b++) {
      for (int k = 0; k < beside[b]; k++)
        if (!fork()) {
          double start = now(); int found = 0;
          for (int r = 0; r < 4; r++) { found = 0; for (int pid = 1; pid <= 99999; pid++) found += ways[w].f(pid); }
          double ms = (now() - start) / 4;
          if (k == 0) { printf("%-8s %2d at once: %7.1f ms each, found %d\n", ways[w].name, beside[b], ms, found); fflush(stdout); }
          _exit(0);
        }
      while (wait(NULL) > 0) {}
    }
  int pids[4096]; double start = now();
  int n = proc_listallpids(pids, sizeof pids);
  printf("list: %d in %.2f ms, %s\n", n, now() - start, n > 0 ? "ok" : strerror(errno));
}
