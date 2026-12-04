#!/usr/bin/env node
import { runAll } from '../tests/lane/browser.test.mjs';

const filter = process.argv[2] || '';
try {
  await runAll(filter);
} catch (err) {
  console.error(err);
  process.exit(1);
}
