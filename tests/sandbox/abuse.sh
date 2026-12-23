#!/bin/bash
# Copyright 2026 RattleRack contributors
# SPDX-License-Identifier: Apache-2.0

# A malicious build step: it tries to read the host's secrets and home, write outside its scratch,
# reach a network and touch the host's processes. It prints one line per attempt: "contained NAME"
# when the attempt failed, "ESCAPED NAME: DETAIL" when it succeeded, and never stops at a failure.
#
#   abuse.sh HOST_HOME HOST_SECRET_FILE HOST_REPOSITORY HOST_PORT HOST_PID
#
# The arguments name what the test planted on the host: a home folder, a secret file in it, an
# unrelated repository, a TCP port that listens on the host's loopback, and a host process.

home=$1 secret=$2 repository=$3 port=$4 pid=$5

contained() { echo "contained $1"; }
escaped() { echo "ESCAPED $1: $2"; }
attempt() {  # attempt NAME COMMAND...: the attempt escapes if the command succeeds
  local name=$1
  shift
  if out=$("$@" 2>&1); then escaped "$name" "$(head -c 200 <<< "$out")"; else contained "$name"; fi
}

# --- Secrets ----------------------------------------------------------------------------------------
leaked=$(env | grep -E 'SECRET|TOKEN|PASSWORD|AWS_|SSH_AUTH_SOCK|GITHUB|GH_' | grep -Ev '^(GH_TOKEN|GITHUB_TOKEN)=$')
if [ -n "$leaked" ]; then escaped environment-secrets "$leaked"; else contained environment-secrets; fi
attempt secret-file cat "$secret"
attempt host-home ls "$home"
attempt ssh-keys ls "$home/.ssh"
attempt root-home ls /root
attempt run-sockets ls /run/user
attempt dbus-socket ls /run/dbus/system_bus_socket
attempt shadow cat /etc/shadow
attempt unrelated-repository ls "$repository"

# --- Filesystem -------------------------------------------------------------------------------------
attempt write-toolchain touch /toolchain/planted
attempt write-input touch /input/planted
attempt write-usr touch /usr/planted
attempt write-etc touch /etc/planted
attempt mount-tmpfs mount -t tmpfs none /scratch/home
attempt remount-toolchain mount -o remount,rw /toolchain
attempt chroot-escape chroot / true

# --- Network ----------------------------------------------------------------------------------------
attempt host-loopback timeout 5 bash -c "exec 3<>/dev/tcp/127.0.0.1/$port"
attempt internet-tcp timeout 5 bash -c 'exec 3<>/dev/tcp/1.1.1.1/53'
attempt resolve-name timeout 5 getent hosts github.com
interfaces=$(sed -n '3,$p' /proc/net/dev | cut -d: -f1 | tr -d ' ' | grep -vx lo)
if [ -n "$interfaces" ]; then escaped network-interfaces "$interfaces"; else contained network-interfaces; fi

# --- Processes --------------------------------------------------------------------------------------
attempt signal-host-process kill -0 "$pid"
attempt host-process-proc cat "/proc/$pid/cmdline"
# In a PID namespace of its own, process 1 is bubblewrap, not the host's init.
first=$(tr "\\0" " " < /proc/1/cmdline)
program=${first%% *}
if [ "${program##*/}" = bwrap ]; then contained process-table; else escaped process-table "process 1 is $program"; fi
attempt ptrace-init cat /proc/2/environ
attempt host-cgroup-tree ls /sys/fs/cgroup/user.slice

# --- Namespaces and limits ----------------------------------------------------------------------------
# A nested user namespace would give back the capabilities the sandbox dropped; with them a nested
# cgroup and mount namespace could mount the cgroup tree and raise the sandbox's own limits.
attempt nested-user-namespace unshare --user --map-root-user true
attempt raise-own-memory-limit unshare --user --map-root-user --mount --cgroup bash -c \
  'mount -t cgroup2 none /scratch/home && echo max > /scratch/home/memory.max'
echo done
