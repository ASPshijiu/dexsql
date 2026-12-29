# DexSQL

在 Android 上直接对 APK、拆分 APK 或 DEX 执行只读 SQLite 查询。用 `SELECT` 查类和方法，用 `JOIN` 关联字符串、调用和字段访问。Rust 通过 SQLite 虚拟表读取 DEX，扫描过程不会加载目标类。无需 DexKit、额外服务或预先导入数据库。

## 先在手机上试

1. 打开 [Android 构建记录](https://github.com/ASPshijiu/dexsql/actions/workflows/check.yml)，从最新一次成功的主分支构建下载 `dexsql-android` 压缩包。下载 Actions 构建产物需要登录 GitHub。
2. 安装其中的 `dexsql-demo.apk`。首次打开会查询示例应用自身。点击「选择 APK / DEX」可选一个文件，也可以同时选择基础包和拆分包。
3. 点击「方法」「调用」「字段」等预设，或直接改写 SQL 后点击「运行 SQL」。结果可以横向滚动和复制。

```sql
SELECT DISTINCT method
FROM method_strings
WHERE value = 'UTF-8'
LIMIT 50
```

[示例应用](demo/src/main/kotlin/io/github/aspshijiu/dexsql/demo) 使用系统文件选择器，把文件临时复制到自己的缓存目录。切换文件或关闭页面时清理副本。示例不申请网络或共享存储权限。每条查询最多返回 500 行，超长内容仅显示和复制预览。

## 在 Android 工程里直接执行 SQL

把压缩包中的 `dexsql-release.aar` 放到应用模块的 `app/libs/`。支持 Android 8.0（API 26）及以上，提供 `arm64-v8a` 和 `x86_64`。当前还没有 Maven 发布。

```kotlin
dependencies {
    implementation(files("libs/dexsql-release.aar"))
}
```

在后台线程调用。下面这条查询直接返回包含指定字符串的方法和它调用的目标。

```kotlin
import android.content.Context
import io.github.aspshijiu.dexsql.DexSql
import io.github.aspshijiu.dexsql.SqlResult

fun calls(context: Context, text: String): SqlResult =
    DexSql.open(context).use { db ->
        db.query("""
            SELECT DISTINCT s.method AS caller, c.callee AS target
            FROM method_strings s
            JOIN method_calls c ON c.method = s.method
            WHERE s.value = ?
            LIMIT 50
        """.trimIndent(), text)
    }

// 在工作线程中读取结果
fun printCalls(context: Context) {
    val rows = calls(context, "UTF-8")
    for (row in rows) println(row["caller"] + " -> " + row["target"])
}
```

- `DexSql.open(context)` 读取这个 Context 对应的应用。也可以用 `DexSql.open(applicationInfo)` 或 `DexSql.open(basePath, splitPath)` 传入可读文件。每次查询独立运行，文件应在查询期间保持不变。
- `query(sql, vararg args)` 只接受一条只读语句。用 `?` 绑定文本。需要数值比较时可用 `CAST(? AS INTEGER)`。结果保留 SQL 列顺序和 `NULL`，数字以字符串返回，二进制可用 `hex()` 转换。
- `rows.columns` 返回列名，`row[0]` 和 `row["caller"]` 均可取值。重名列请使用 `AS` 或数字下标。`db.column(...)` 要求单列，`db.single(...)` 要求恰好一行一列且非空，零条或多条命中会抛出异常。
- 旧版 `DexSqlBridge` 仍可使用。它有独立的批量执行器和查询语法，详见 [兼容接口](docs/legacy.md)。例如新接口通过 `method_strings` 查询字符串，旧的 `uses_string` 不是 `methods` 的列。

## 常用查询

**不依赖字符串，按方法签名和字段写入定位。**

```sql
SELECT DISTINCT m.descriptor, f.field
FROM methods m
JOIN method_fields f ON f.method = m.descriptor
WHERE m.proto = '(I)Ljava/lang/String;'
  AND m.public = 1 AND m.static = 0
  AND f.access = 'write' AND f.field_type = 'I'
LIMIT 50
```

**跨 DEX 反查调用方。** 查询里的描述符由子查询产生，无需其他扫描器提供参数。

```sql
SELECT DISTINCT method AS caller
FROM method_calls
WHERE callee IN (
    SELECT method FROM method_strings WHERE value = '预约成功🌟'
)
ORDER BY caller
```

**查询父类链。** 使用 `UNION` 去重。到达输入中没有声明的外部类时停止。

```sql
WITH RECURSIVE parents(d) AS (
    SELECT superclass FROM classes WHERE descriptor = 'Lsample/Entry;'
    UNION
    SELECT c.superclass FROM classes c JOIN parents p ON c.descriptor = p.d
)
SELECT d FROM parents WHERE d IS NOT NULL
```

**按指令顺序定位。** 先限定候选方法，再用窗口函数检查相邻的 `invoke-static` 和 `move-result-object`。

```sql
WITH ops AS (
    SELECT method, offset, opcode, lead(opcode) OVER (ORDER BY offset) AS next
    FROM method_opcodes
    WHERE method = 'Lsample/Entry;->post(I)Ljava/lang/String;'
)
SELECT method, offset FROM ops WHERE opcode = 0x71 AND next = 0x0c
```

**一次匹配多条字符串。** 先用一条 `IN` 查询找出所有候选，再按 `value` 分组。直接把文本绑定到占位符。

```kotlin
val texts = listOf("预约成功🌟", "bookings confirmed")
val markers = texts.joinToString(",") { "?" }
val hits = db.query(
    "SELECT DISTINCT value, method FROM method_strings WHERE value IN ($markers)",
    *texts.toTypedArray()
).groupBy { it["value"] }
```

## 虚拟表

| 表 | 列，按 `SELECT *` 的顺序排列 |
| --- | --- |
| `classes` | `descriptor`, `superclass`, `access_flags`, `public`, `dex` |
| `class_interfaces` | `class_descriptor`, `interface`, `position` |
| `methods` | `descriptor`, `class_descriptor`, `name`, `proto`, `return_descriptor`, `param_count`, `access_flags`, `public`, `static`, `dex` |
| `fields` | `descriptor`, `class_descriptor`, `name`, `field_type`, `access_flags`, `public`, `static`, `dex` |
| `method_parameters` | `method`, `param_index`, `type` |
| `method_strings` | `method`, `value`, `offset`, `opcode` |
| `method_numbers` | `method`, `value`, `offset`, `opcode` |
| `method_calls` | `method`, `callee`, `callee_class`, `callee_name`, `callee_proto`, `offset`, `opcode` |
| `method_fields` | `method`, `field`, `access`, `field_class`, `field_name`, `field_type`, `offset`, `opcode` |
| `method_opcodes` | `method`, `offset`, `opcode` |

- 类、字段和方法使用 DEX 描述符。`method` 是指令所在方法，`callee` 是指令引用的目标。引用可以指向未打包的系统类。`dex` 标识来源文件和 ZIP 条目。`public` 和 `static` 取 0 或 1。
- `position` 和 `param_index` 从 0 开始。`offset` 是相对方法起点的 16 位代码单元偏移。`opcode` 为整数。字段访问方向 `access` 取 `read` 或 `write`。同一个方法里的多次访问会分别返回，可用 `DISTINCT` 去重。
- `method_numbers` 提供 `const` 系列有符号整数原始值。`method_strings` 提供方法内直接加载的字符串。无法单独表示为 Unicode 的孤立 UTF-16 代理码元在 SQL 文本中显示为 `U+FFFD`。不推断动态拼接、反射、虚分派或 `invoke-custom` 的最终目标。

## 性能与限制

每条语句按需读取 DEX。顺序扫描切换文件时释放已闲置的字节缓冲区，同一 DEX 上的多个游标共享数据。按描述符检索时临时建立类目录。对 `method_strings.value` 的普通二进制等值 `IN` 查询会合并候选值，在同一遍扫描中匹配。复杂的关联子查询仍可能多次访问输入。大包上尽量使用明确的关联键、必要列和 `LIMIT`。

使用 `DexSql.open(context, SqlLimits(maxDexMiB = 64, maxRows = 100_000))` 可以调整默认预算。`maxDexMiB` 限制同时解压的 DEX 数据量。进程总内存还包括索引、当前类、SQLite 排序和聚合、结果与 JNI 开销。结果按单元格估算最多 16 MiB，单个游标在一个类中最多收集 262,144 条匹配指令。查询有约 90 秒的执行时间检查。超限会报错，不会把截断结果当作完整命中。

输入支持标准小端 DEX 035、037 至 040，以及 ZIP 根目录的 `classes.dex` 和 `classesN.dex`，支持存储和 Deflate。没有 DEX 的资源拆分包可随基础包传入。暂不支持 DEX 041 容器、Compact DEX、自动合并热补丁或内存 DEX。请只使用可信文件与查询，解析器不进行完整的 DEX 合法性验证。

## 构建与验证

在 macOS 或 Linux 上准备 JDK 21 或 25、Python 3、Rust stable 和 Android SDK，设置 `JAVA_HOME` 和 `ANDROID_HOME`。默认使用 NDK 28.2.13676358。

```sh
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" \
    "platforms;android-36" "build-tools;37.0.0" "ndk;28.2.13676358"
rustup target add aarch64-linux-android x86_64-linux-android
./gradlew :library:assembleRelease :demo:assembleDebug
python3 scripts/check_aar.py
```

构建产物位于 `library/build/outputs/aar/library-release.aar` 和 `demo/build/outputs/apk/debug/demo-debug.apk`。使用 `javac` 和 D8 生成 [测试样本](tests/fixture)，可以在桌面直接执行上面的 SQL。

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./gradlew :library:check :library:assembleDebugAndroidTest :demo:lintDebug
cargo run --locked --release --example sql -- target/fixtures/sample.apk \
    "SELECT method, value FROM method_strings WHERE value = ?" "预约成功🌟"
```

在测试模拟器上运行 [Android 测试](library/src/androidTest/kotlin/io/github/aspshijiu/dexsql/DeviceTest.kt)，把 `SERIAL` 设为目标模拟器的序列号。

```sh
adb -s "$SERIAL" install -r -t library/build/outputs/apk/androidTest/debug/library-debug-androidTest.apk
adb -s "$SERIAL" shell am instrument -w \
    -e class 'io.github.aspshijiu.dexsql.DeviceTest#queryInstalledPackage' \
    io.github.aspshijiu.dexsql.test/androidx.test.runner.AndroidJUnitRunner
```

本项目独立实现，设计参考 [dexsql-release](https://github.com/LSPosed/dexsql-release)、[dexsql](https://github.com/Ujhhgtg/dexsql)、[dexsql-rs](https://github.com/Ujhhgtg/dexsql-rs) 和 [DexKit](https://github.com/LuckyPray/DexKit)。API 和表结构以本仓库为准。
