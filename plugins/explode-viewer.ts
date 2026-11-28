import { spawn } from "node:child_process";
import path from "node:path";

const CRATE = path.resolve(import.meta.dirname, "../viewer/Cargo.toml");

export function openViewer(dir: string, name: string, log: (message: string) => void): () => void {
  log("mock-runner: opening the explode viewer (the first run compiles it, which takes a few minutes)");
  const child = spawn("cargo", ["run", "--release", "--quiet", "--manifest-path", CRATE, "--", dir, name], {
    stdio: "inherit",
    env: { ...process.env, CARGO_TARGET_DIR: path.join(path.dirname(CRATE), "target") },
  });
  child.on("error", (e) => log(`mock-runner: the explode viewer could not start: ${e.message}`));
  child.on("exit", (code) => {
    if (code) log(`mock-runner: the explode viewer stopped with code ${code}`);
  });
  return () => {
    if (child.exitCode === null) child.kill();
  };
}
