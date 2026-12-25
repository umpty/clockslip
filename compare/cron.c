/*
 * Runs the real main loop of cron on a clock that is not real, and prints the
 * jobs that it starts. It is linked with the object files of cron, except for
 * the one that starts processes.
 *
 * usage: cron <from> <until>, with the cases as files in /etc/cron.d
 *        cron, to print the entries that cron reads from its files
 */

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#ifdef CRONIE
#include "config.h"
#include "cronie_common.h"
#include "macros.h"
#include "globals.h"
#include "structs.h"
#include "funcs.h"
#define FILE_OF(user) (user)->tabname
#else
#include "cron.h"
#define FILE_OF(user) (user)->name
#endif

int cron_main(int argc, char *argv[]);

static time_t now;
static time_t end;
static int only_entries;
static int loaded;

void __real_load_database(cron_db *db);

static void print_entries(cron_db *db) {
	const char *c;
	user *u;
	entry *e;

	for (u = db->head; u != NULL; u = u->next)
		for (e = u->crontab; e != NULL; e = e->next) {
			printf("entry %s ", FILE_OF(u));
			for (c = e->cmd; *c != '\0'; c++)
				printf("%02x", (unsigned char)*c);
			printf("\n");
		}
	fflush(stdout);
	_exit(0);
}

#ifdef CRONIE
int __wrap_load_database(cron_db *db) {
	if (!loaded) {
		loaded = 1;
		((int (*)(cron_db *))__real_load_database)(db);
		if (only_entries)
			print_entries(db);
	}
	return 0;
}
#else
void __wrap_load_database(cron_db *db) {
	if (!loaded) {
		loaded = 1;
		__real_load_database(db);
		if (only_entries)
			print_entries(db);
	}
}
#endif

void __wrap_check_orphans(cron_db *db) {
	(void)db;
}

time_t __wrap_time(time_t *out) {
	if (out != NULL)
		*out = now;
	return now;
}

int __wrap_gettimeofday(struct timeval *tv, void *zone) {
	(void)zone;
	tv->tv_sec = now;
	tv->tv_usec = 0;
	return 0;
}

static void pass(unsigned int seconds) {
	now += seconds;
	if (now > end) {
		fflush(stdout);
		_exit(0);
	}
}

unsigned int __wrap_sleep(unsigned int seconds) {
	pass(seconds);
	return 0;
}

int __wrap_pselect(int count, void *in, void *out, void *other,
	const struct timespec *timeout, const void *mask) {
	(void)count, (void)in, (void)out, (void)other, (void)mask;
	pass((unsigned int)timeout->tv_sec);
	return 0;
}

int __wrap_select(int count, void *in, void *out, void *other,
	struct timeval *timeout) {
	(void)count, (void)in, (void)out, (void)other;
	pass((unsigned int)timeout->tv_sec);
	return 0;
}

#ifdef CRONIE
void __wrap_log_it(const char *user, PID_T pid, const char *event,
	const char *detail, int err) {
	(void)user, (void)pid, (void)err;
#else
void __wrap_log_it(const char *user, int pid, const char *event,
	const char *detail) {
	(void)pid;
	if (strcmp(event, "ERROR") == 0) {
		printf("bad %s\n", user);
		return;
	}
#endif
	if (strncmp(event, "bad ", 4) == 0 || strcmp(event, "missing newline before EOF") == 0)
		printf("bad %s\n", detail);
}

void job_add(entry *e, user *u) {
	(void)e;
	printf("run %s %lld\n", FILE_OF(u), (long long)(now - now % 60));
}

int job_runqueue(void) {
	return 0;
}

#ifndef CRONIE
int job_runqueue_now(void) {
	return 0;
}
#endif

int main(int argc, char *argv[]) {
#ifdef CRONIE
	char *arguments[] = {"crond", "-n", "-i", "-p", NULL};
#else
	char *arguments[] = {"cron", "-f", NULL};
#endif
	only_entries = argc == 1;
	if (argc == 3) {
		now = atoll(argv[1]);
		end = atoll(argv[2]);
	}
	return cron_main((int)(sizeof arguments / sizeof *arguments) - 1, arguments);
}
