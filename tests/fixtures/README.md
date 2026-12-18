# Fixtures

`sorted_search/` is a verified binary search written against Rattle at commit 3237c1496 (see
`~/tools/rattle-try/out/own-program.md` on the author's machine). Its proofs follow the templates in
Rattle's `skills/rattle/SKILL.md` (Apache-2.0, Anthropic PBC).

Tests copy it into the Rattle module as `tests/programs/rattlekit_<test>_<pid>/`, rename the crate,
run, and delete the copy.
