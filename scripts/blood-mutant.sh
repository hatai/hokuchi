#!/bin/sh
# Pathogen calls this in place of `blood`, for each mutant.
# `blood test` builds every test on its own when the code does not compile. That takes minutes for
# blood/server.blood, and `blood check` finds the same mistake in seconds. So this checks first, and
# answers for the tests if the check finds a mistake.
set -eu

case "$* " in
*' --list '*) ;; # This runs no tests, so it is quick.
'test '*)
	# `ok` is false only for mistakes. The advice of `blood lint` does not change it.
	# Pathogen reads a refusal without a test as "this change does not compile". If the check gives no
	# answer, for example without enough memory, the tests decide.
	refusal=$(blood check --json | node -e '
		const { ok, diagnostics } = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
		const why = ok === false && diagnostics?.[0];
		if (why) console.log(JSON.stringify({ choices: [], refusals: [{ name: "", why }] }));
	' 2>/dev/null) || refusal=
	if [ -n "$refusal" ]; then
		printf '%s\n' "$refusal"
		exit 2
	fi
	;;
esac

# Pathogen stops a run that takes too long, so `blood` has to take the place of this shell.
exec blood "$@"
