#!/bin/sh
# Wixzel OS boot health check (ADR-0026, architecture §4.13): a new image
# that fails this is rolled back by greenboot. Kept to what must work for
# the user to get back in and update again: the firewall, the login
# screen, and the broker's binaries.
set -eu
systemctl is-active --quiet nftables.service
systemctl is-active --quiet greetd.service
/usr/bin/capd --version >/dev/null
