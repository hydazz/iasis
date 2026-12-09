import { defineConfig } from "oxlint";

export default defineConfig({
  ignorePatterns: [
    "dist/**",
    ".tanstack/**",
    ".wrangler/**",
    "src/routeTree.gen.ts",
    "worker-configuration.d.ts",
  ],
  plugins: ["eslint", "typescript", "unicorn", "oxc", "import", "react"],
  categories: { correctness: "error", suspicious: "error" },
  env: { builtin: true, browser: true, node: true },
  options: { typeAware: true },
  rules: {
    "no-console": ["warn", { allow: ["warn", "error"] }],
    "no-debugger": "error",
    eqeqeq: ["error", "always", { null: "ignore" }],
    "no-unused-vars": [
      "error",
      { argsIgnorePattern: "^_", varsIgnorePattern: "^_", ignoreRestSiblings: true },
    ],
    "no-var": "error",
    "prefer-const": "error",
    "react/jsx-key": "error",
    "react/rules-of-hooks": "error",
    "react/react-in-jsx-scope": "off",
    "import/no-duplicates": "error",
    "import/no-self-import": "error",
    "import/no-unassigned-import": ["error", { allow: ["**/*.css"] }],
    "typescript/no-deprecated": "warn",
    // Router matches flag a URL with no route only through `_notFound`.
    "no-underscore-dangle": ["error", { allow: ["_notFound"] }],
  },
});
