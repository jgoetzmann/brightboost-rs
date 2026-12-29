#!/bin/bash
# usage: start-rust.sh <straight|folded> <port>
export VARIANT=$1 PORT=$2 SESSION_SECRET=baseline-local-only DATABASE_URL=postgresql://postgres@localhost:5435/brightboost_test
exec ../target/release/slice-server
