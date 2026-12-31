import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";

type Coverage = Record<string, { s: Record<string, number> }>;

test("coverage includes unimported source without loading it or counting excluded files", () => {
  const backend = resolve(__dirname, "../..");
  const root = mkdtempSync(join(backend, ".coverage-discovery-"));
  try {
    for (const file of ["jest.config.cjs", "tsconfig.json"]) {
      copyFileSync(join(backend, file), join(root, file));
    }
    mkdirSync(join(root, "test"));
    mkdirSync(join(root, "src/utils"), { recursive: true });
    writeFileSync(join(root, "test/jest.setup.ts"), "export {};\n");
    writeFileSync(
      join(root, "test/example.test.ts"),
      'import { answer } from "../src/used";\ntest("answer", () => expect(answer).toBe(42));\n',
    );
    const used = join(root, "src/used.ts");
    const unused = join(root, "src/unused.ts");
    writeFileSync(used, "export const answer = 42;\n");
    writeFileSync(
      unused,
      'throw new Error("this module must stay unloaded");\n',
    );
    writeFileSync(join(root, "src/types.d.ts"), "export type Name = string;\n");
    writeFileSync(
      join(root, "src/utils/location.ts"),
      "export const excluded = 1;\n",
    );

    execFileSync(
      process.execPath,
      [
        require.resolve("jest/bin/jest"),
        "--config",
        "jest.config.cjs",
        "--ci",
        "--runInBand",
        "--coverage",
        "--coverageReporters=json",
        "--cacheDirectory=.jest-cache",
        "--runTestsByPath",
        "test/example.test.ts",
      ],
      { cwd: root, stdio: "pipe", timeout: 30000 },
    );

    const report = JSON.parse(
      readFileSync(join(root, "coverage/coverage-final.json"), "utf8"),
    ) as Coverage;
    expect(Object.keys(report).sort()).toEqual([unused, used].sort());
    expect(Object.values(report[used].s)).toContain(1);
    expect(Object.values(report[unused].s)).toEqual([0]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}, 35000);
