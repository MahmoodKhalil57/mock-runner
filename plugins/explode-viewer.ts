import { spawn, type ChildProcess } from "node:child_process";
import path from "node:path";

const RUNNER = path.resolve(import.meta.dirname, "..");
const RENDERER = path.join(RUNNER, "renderer");
const VIEWER = path.join(RUNNER, "viewer");
const SERVE = path.join(RUNNER, "cli", "serve.ts");
const exe = (dir: string, name: string) =>
  path.join(dir, "target", "release", process.platform === "win32" ? `${name}.exe` : name);

function build(dir: string, log: (message: string) => void) {
  return new Promise<boolean>((resolve) => {
    const child = spawn("cargo", ["build", "--release", "--quiet", "--manifest-path", path.join(dir, "Cargo.toml")], {
      stdio: "inherit",
      env: { ...process.env, CARGO_TARGET_DIR: path.join(dir, "target") },
    });
    child.on("error", (e) => {
      log(`mock-runner: cargo could not start: ${e.message}`);
      resolve(false);
    });
    child.on("exit", (code) => resolve(code === 0));
  });
}

export function openViewer(project: string, name: string, log: (message: string) => void): () => void {
  let child: ChildProcess | null = null;
  let closed = false;
  log("mock-runner: building the live preview (the first build compiles Blitz and GPUI, which takes several minutes)");
  void (async () => {
    if (!(await build(RENDERER, log)) || !(await build(VIEWER, log)) || closed) {
      if (!closed) log("mock-runner: the live preview did not build");
      return;
    }
    child = spawn(exe(VIEWER, "config-viewer"), [project, exe(RENDERER, "config-renderer"), SERVE, name], {
      cwd: project,
      stdio: "inherit",
    });
    child.on("error", (e) => log(`mock-runner: the live preview could not start: ${e.message}`));
    child.on("exit", (code) => {
      if (code) log(`mock-runner: the live preview stopped with code ${code}`);
    });
  })();
  return () => {
    closed = true;
    if (child && child.exitCode === null) child.kill();
  };
}
