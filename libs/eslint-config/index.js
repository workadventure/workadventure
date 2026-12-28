
import eslint from '@eslint/js';
import tseslint from "typescript-eslint";
import rxjs from "@smarttools/eslint-plugin-rxjs";
import { defineConfig, globalIgnores } from "eslint/config";

import parser from "svelte-eslint-parser";
import importPlugin from 'eslint-plugin-import';
import svelte from 'eslint-plugin-svelte';
import globals from 'globals';
import listeners from "eslint-plugin-listeners";


export function generateConfig(tsconfigRootDir) {
    return defineConfig([
        globalIgnores(["**/generated/*.ts", "**/i18n-*.ts"]),
        eslint.configs.recommended,
        ...tseslint.configs.recommendedTypeChecked,

        importPlugin.flatConfigs.recommended,
        importPlugin.flatConfigs.typescript,
        rxjs.configs.recommended,
        ...svelte.configs.recommended,
        {
            languageOptions: {
                parserOptions: {
                    projectService: true,
                    tsconfigRootDir: tsconfigRootDir,
                },
                globals: {
                    ...globals.browser,
                    ...globals.node
                }
            }
        },
        {
            files: ["**/*.svelte"],

            languageOptions: {
                parserOptions: {
                    projectService: true,
                    extraFileExtensions: ['.svelte'], // Add support for additional file extensions, such as .svelte
                    parser: tseslint.parser,
                }
            },
        },
        {
            files: [
                "{src,src-ui,tests}/**/*.ts",
                "{src,tests}/**/*.js",
                "{src,src-ui,tests}/**/*.svelte"
            ],
            ignores: [
                "**/generated/*.ts",
                "**/i18n/i18n-*.ts"
            ],

            languageOptions: {
                globals: {
                    Atomics: "readonly",
                    SharedArrayBuffer: "readonly",
                },

                ecmaVersion: "latest",
                sourceType: "module",

                parserOptions: {
                    projectService: true,
                    tsconfigRootDir: import.meta.dirname,
                    extraFileExtensions: [".svelte"],
                },
            },
        },
        {
            plugins: {
                rxjs: rxjs,
                listeners: listeners,
            },

            settings: {
                typescript: true,
                node: true,

                "import/resolver": {
                    typescript: {},
                },
            },

            rules: {
                "no-unused-vars": "off",
                "eol-last": ["error", "always"],
                "@typescript-eslint/no-explicit-any": "error",
                "no-throw-literal": "error",
                "no-void": "error",

                "@typescript-eslint/no-unused-vars": ["error", {
                    args: "none",
                    caughtErrors: "all",
                    varsIgnorePattern: "_exhaustiveCheck",
                    enableAutofixRemoval: {
                        imports: true,
                    },
                }],

                "@typescript-eslint/no-empty-function": "off",
                "@typescript-eslint/ban-ts-comment": ["error", {
                    'ts-ignore': 'allow-with-description',
                }],
                "@typescript-eslint/no-unsafe-enum-comparison": "off",
                "@typescript-eslint/no-redundant-type-constituents": "off",

                // To automatically add "type" to type imports
                "@typescript-eslint/consistent-type-imports": "error",
                "@typescript-eslint/no-import-type-side-effects": "error",

                "import/order": "error",
                "no-async-promise-executor": "error",
                "no-await-in-loop": "error",
                "no-promise-executor-return": "error",
                "require-atomic-updates": "error",
                "prefer-promise-reject-errors": "error",
                "rxjs/no-ignored-subscription": "error",
                "svelte/require-each-key": "error",

                "svelte/valid-compile": ["error", {
                    ignoreWarnings: true,
                }],

                // Disable this rule because svelte-check uses different warning codes than eslint-plugin-svelte.
                // The svelte-ignore comments are needed for svelte-check but appear as "unused" to eslint.
                "svelte/no-unused-svelte-ignore": "off",

                "import/default": "off",
                "import/no-named-as-default": "off",
                "import/no-named-as-default-member": "off",
                "svelte/no-ignored-unsubscribe": "error",
                "preserve-caught-error": "error",
            },
        }
    ]);
}
