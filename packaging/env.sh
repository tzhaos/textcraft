#!/usr/bin/env bash
# Shared version and metadata definitions sourced by storytold/craft-common-actions
# (`resolve-version`, `export-app-build-env`) and TextCraft's packaging scripts.

export ENV_PREFIX="TEXTCRAFT"
export APP_NAME="textcraft"
export APP_TITLE="TextCraft"
export APP_BUNDLE_ID="io.github.tzhaos.textcraft"

if [ -z "${VERSION:-}" ]; then
  VERSION="$(sed -n '/^\[workspace\.package\]/,/^\[/{s/^version *= *"\([^"]*\)".*/\1/p;}' Cargo.toml | head -n 1)"
fi
export VERSION
