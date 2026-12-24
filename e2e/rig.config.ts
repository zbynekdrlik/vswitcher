import { defineConfig } from '@playwright/test';
import all from './playwright.config.ts';

// Against a vswitcher that cuts real cameras, at VSWITCHER_AT (scripts/rig_test.py). There is only one, so one test at a
// time.
export default defineConfig({ ...all, testDir: 'rig', fullyParallel: false, workers: 1, reporter: 'list' });
