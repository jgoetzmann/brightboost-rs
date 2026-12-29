#!/bin/bash
cd $BRIGHTBOOST/backend
export NODE_ENV=production PORT=3000 SESSION_SECRET=baseline-local-only DATABASE_URL=postgresql://postgres@localhost:5435/brightboost_test DIRECT_URL=postgresql://postgres@localhost:5435/brightboost_test
exec node dist/src/server.js
