"""Validate both packaged shared objects, including their exported JNI entry point."""
import io
import os
import platform
import subprocess
import sys
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
aar = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "library/build/outputs/aar/library-release.aar"
ndk = Path(os.environ.get("ANDROID_NDK_HOME") or Path(os.environ["ANDROID_HOME"]) / "ndk/28.2.13676358")
host = {"Darwin": "darwin-x86_64", "Linux": "linux-x86_64"}[platform.system()]
readelf = ndk / "toolchains/llvm/prebuilt" / host / "bin/llvm-readelf"
abis = {"arm64-v8a": "AArch64", "x86_64": "X86-64"}
symbols = [f"Java_io_github_aspshijiu_dexsql_Native_{name}" for name in ("scan", "select")]
with zipfile.ZipFile(aar) as archive:
    assert archive.testzip() is None
    with zipfile.ZipFile(io.BytesIO(archive.read("classes.jar"))) as jar:
        for name in ("Native", "DexSql", "SqlLimits", "SqlResult", "SqlRow", "DexSqlBridge", "MethodQuery", "QueryBatch", "ScanOptions"):
            jar.getinfo(f"io/github/aspshijiu/dexsql/{name}.class")
    assert b"io.github.aspshijiu.dexsql.Native" in archive.read("proguard.txt")
    for abi, machine in abis.items():
        library = archive.read(f"jni/{abi}/libdexsql_android.so")
        output = subprocess.check_output(
            [readelf, "--dyn-syms", "-W", "-l", "-h", "-"], input=library
        ).decode().splitlines()
        assert any("Machine:" in line and machine in line for line in output)
        for symbol in symbols:
            assert any(line.endswith(" " + symbol) and "GLOBAL" in line and " UND " not in line for line in output)
        loads = [line.split() for line in output if line.strip().startswith("LOAD ")]
        assert loads and all(int(row[-1], 16) >= 16384 for row in loads)
        print(f"{abi} | {len(library)} bytes | JNI symbols and 16 KiB alignment OK")
