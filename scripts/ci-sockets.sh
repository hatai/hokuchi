#!/bin/sh
# Makes the local sockets of a CI machine late and small, for the tests of the servers.
# Linux usually hands data to a socket on the same machine before `write` returns, but not on a busy
# machine. Here another CPU always does it, so a test that expects the data at once fails in CI too.
# A small limit for the send buffer finds the tests that expect the system to take a lot of data.
set -eu
printf '%x' $(((1 << $(nproc)) - 1)) | sudo tee /sys/class/net/lo/queues/rx-0/rps_cpus
sudo sysctl net.ipv4.tcp_wmem='4096 16384 262144'
