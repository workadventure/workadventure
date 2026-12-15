// One type check of the whole project per commit: svelte-check when a .svelte file is staged (it also checks the .ts
// files), the quicker incremental tsc otherwise. Neither takes the staged file names: svelte-check ignores them, and tsc
// ignores tsconfig.json when given some.
const svelteCheck =
    'cross-env NODE_PATH=./node_modules svelte-check --compiler-warnings "a11y-media-has-caption:ignore,a11y-no-onchange:ignore,a11y-autofocus:ignore,a11y-click-events-have-key-events:ignore,security-anchor-rel-noreferrer:ignore"';
const tsc = "tsc --noEmit --incremental --tsBuildInfoFile node_modules/.cache/tsc.tsbuildinfo";

export default {
    "*.{ts,svelte}": ["eslint --fix", "prettier --write"],
    // The same files under a second key, so the type check runs alongside eslint and prettier.
    "*.{svelte,ts}": (files) => (files.some((file) => file.endsWith(".svelte")) ? svelteCheck : tsc),
};
