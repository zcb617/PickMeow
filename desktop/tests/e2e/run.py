"""Run from desktop/ via npm run test:e2e [-- module.Class.method]."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from app import DESKTOP, process


def main():
    tests = unittest.defaultTestLoader
    suite = (tests.loadTestsFromNames(sys.argv[1:]) if sys.argv[1:] else
             tests.discover(str(Path(__file__).parent), pattern="test_*.py"))
    if not suite.countTestCases():
        sys.exit("未发现 test_*.py 中的测试方法")

    driver = shutil.which("WebKitWebDriver") or DESKTOP / ".local/e2e-tools/usr/bin/WebKitWebDriver"
    if not os.access(driver, os.X_OK):
        sys.exit("缺少 WebKitWebDriver，请安装 webkit2gtk-driver")
    os.environ["E2E_DRIVER"] = str(driver)
    target = Path(os.environ["CARGO_TARGET_DIR"]) if os.environ.get("CARGO_TARGET_DIR") else DESKTOP.parent / "target"

    with process(["node", "tests/e2e/server.mjs"], cwd=DESKTOP, stdout=subprocess.PIPE, text=True) as vite:
        ready = vite.stdout.readline().strip().split()
        if len(ready) != 2 or ready[0] != "ready" or not ready[1].isdigit():
            sys.exit("E2E Vite 启动失败，未能分配可用端口")
        dev_url = f"http://127.0.0.1:{int(ready[1])}"
        os.environ['SOCIAL_DEV_URL'] = dev_url
        subprocess.run([
            "cargo", "build", "--locked", "--bin", "social-desktop",
            "--manifest-path", "src-tauri/Cargo.toml", "--target-dir", str(target),
        ], check=True, cwd=DESKTOP)

        with tempfile.TemporaryDirectory(prefix="social-e2e-") as tmp:
            # Pin the freshly built executable even if another checkout builds concurrently.
            binary = Path(tmp) / "social-desktop"
            shutil.copy2(target / "debug/social-desktop", binary)
            os.environ["E2E_BINARY"] = str(binary)
            result = unittest.TextTestRunner(verbosity=2).run(suite)
            return 0 if result.wasSuccessful() and result.testsRun > len(result.skipped) else 1


if __name__ == "__main__":
    sys.exit(main())
