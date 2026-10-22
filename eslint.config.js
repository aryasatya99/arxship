// ESLint for the window code and its tests (scripts/test_all.sh, suite
// "eslint"): the recommended JavaScript and TypeScript rules, nothing more.
import js from "@eslint/js";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  { ignores: ["dist/", "node_modules/", "src-tauri/", "backend/", "sdk/", "test-results/", "**/*.backup*", "src/styles-finder-*"] },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    files: ["src/**/*.ts", "tests/**/*.ts", "*.ts", "*.js"],
    languageOptions: { globals: { ...globals.browser, ...globals.node } },
    rules: {
      // `_name` marks a value that is unused on purpose.
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", varsIgnorePattern: "^_" }],
    },
  },
  {
    // Playwright tests reach the IPC mock through `(window as any).__mock`.
    files: ["tests/ui/**/*.ts"],
    rules: { "@typescript-eslint/no-explicit-any": "off" },
  },
);
