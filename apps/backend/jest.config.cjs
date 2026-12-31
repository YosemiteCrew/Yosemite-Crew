/** @type {import('ts-jest').JestConfigWithTsJest} */
// Worker recycling is only needed for coverage runs (see workerIdleMemoryLimit below).
const collectingCoverage = process.argv.includes("--coverage");

module.exports = {
  preset: "ts-jest",
  testEnvironment: "node",
  // Jest discovers untested files only inside these roots.
  roots: ["<rootDir>/test", "<rootDir>/src"],
  testMatch: ["**/?(*.)+(spec|test).ts"],
  moduleFileExtensions: ["ts", "js", "json"],
  collectCoverageFrom: [
    "<rootDir>/src/**/*.ts",
    "!<rootDir>/src/**/*.d.ts",
    "!<rootDir>/src/controllers/merck/merck-response.ts",
    "!<rootDir>/src/controllers/web/organisation-invite.controller.ts",
    "!<rootDir>/src/controllers/web/organisation-room.controller.ts",
    "!<rootDir>/src/middlewares/auth.ts",
    "!<rootDir>/src/routers/healthcare-service.router.ts",
    "!<rootDir>/src/services/integration.service.ts",
    "!<rootDir>/src/utils/location.ts",
    "!<rootDir>/src/utils/org-usage-notifications.ts",
  ],
  coverageDirectory: "<rootDir>/coverage",
  coverageProvider: "v8",
  // Recycle workers ONLY during coverage runs. The v8 coverage provider accumulates
  // scope/context state across the 200+ suites on a long-lived worker, tripping an
  // internal V8 assertion ("# Check failed: needs_context ...") on memory-constrained
  // CI runners. Applying this to the much lighter non-coverage `turbo run test` runs
  // just restarts ts-jest workers needlessly and slows them down, so gate it on --coverage.
  ...(collectingCoverage ? { workerIdleMemoryLimit: "512MB" } : {}),
  setupFilesAfterEnv: ["<rootDir>/test/jest.setup.ts"],
  moduleNameMapper: {
    "^@yosemite-crew/database$":
      "<rootDir>/../../packages/database/src/client.ts",
    "^@yosemite-crew/lib$": "<rootDir>/../../packages/lib/src/index.ts",
    "^@yosemite-crew/(.*)$": "<rootDir>/../../packages/$1/src",
    "^(\\.{1,2}/.*)\\.js$": "$1",
    "^src/(.*)$": "<rootDir>/src/$1",
  },
  transform: {
    "^.+\\.tsx?$": [
      "ts-jest",
      {
        tsconfig: "<rootDir>/tsconfig.json",
        diagnostics: false,
        isolatedModules: true,
      },
    ],
    // Transpile ESM-only dependencies for Jest's CommonJS runtime. The
    // application build is unaffected because tsc never touches node_modules.
    "^.+\\.m?js$": [
      "ts-jest",
      {
        diagnostics: false,
        isolatedModules: true,
        tsconfig: {
          allowJs: true,
          module: "CommonJS",
          target: "ES2022",
          esModuleInterop: true,
        },
      },
    ],
  },
  // Everything in node_modules stays untransformed except jose, raw-body and
  // uuid. The alternation covers both segments of the pnpm layout: the store
  // directory (node_modules/.pnpm/jose@6.2.8/) and the links inside it
  // (.../node_modules/jose/), so neither position matches and those files are
  // handed to the transform above.
  //
  // uuid joined the list at 14.0.2: it publishes `"type": "module"` with a
  // `node` export condition pointing at ESM, and there is no CommonJS build
  // left to fall back to, so every suite that reaches src/middlewares/upload.ts
  // died on `Must use import to load ES Module` before running a single case.
  transformIgnorePatterns: [
    "node_modules/(?!\\.pnpm/(?:jose|raw-body|uuid)@|(?:jose|raw-body|uuid)/)",
  ],
};
