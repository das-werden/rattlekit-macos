#!/bin/sh
# Fast, and proves nothing.
build/rattle build --unproved --crate-name lint_demo --output out lint_demo=src/lib.rt,core,std
