# dexsql

Android 端的只读 DEX 查询库。用 Kotlin DSL 或 SQL 子集描述规则，Rust 通过 JNI 直接扫描 APK、拆分 APK 和标准 DEX，返回按规则分组的描述符。最低支持 Android 8.0（API 26），提供 `arm64-v8a` 和 `x86_64` 两种 ABI。

项目处于早期开发阶段。查询语法和 API 可能调整。当前从源码构建 AAR，尚未发布 Maven 包。

## 在 Android 项目中使用

按下文构建，把 `library/build/outputs/aar/library-release.aar` 复制到应用的 `app/libs/dexsql.aar`。在使用 Kotlin 的应用模块里加入依赖。

```kotlin
dependencies {
    implementation(files("libs/dexsql.aar"))
}
```

查询是同步操作，请放在后台线程。已安装应用可以从 `ApplicationInfo.sourceDir` 和 `splitSourceDirs` 读取。也可以直接传入一个或多个可读的文件路径。

```kotlin
import android.content.Context
import io.github.aspshijiu.dexsql.*

fun scan(context: Context): Map<String, List<String>> =
    DexSqlBridge.create(context).use { db ->
        db.batch {
            method("message") {
                usingEqStrings("预约成功🌟")
                usingStrings("booking")
            }
            method("forward") {
                extendsClass("sample.Page")
                paramTypes("int")
                returnType("java.lang.String")
                isPublic()
                isStatic(false)
                delegates()
            }
            method("callers") {
                calls { usingEqStrings("预约成功🌟") }
            }
            sql("fields", "SELECT descriptor FROM fields WHERE field_type='I'")
        }
    }
```

示例规则对应 [测试样本](tests/fixture)，用于演示怎么写条件。查询自己的应用时要替换相应条件。多个条件按 AND 组合。字符串匹配区分大小写，`usingStrings` 匹配子串，`usingEqStrings` 匹配完整的字符串常量。

仅查询一个方法可以使用 `db.findMethod { ... }`。如果需要绑定，先确认结果唯一，再用实际加载目标类的 ClassLoader 解析。

```kotlin
val rows = DexSqlBridge.open(baseApkPath, splitApkPath).use { db ->
    db.batch {
        method("target") {
            declaredClass("sample.Entry")
            proto("(I)Ljava/lang/String;")
            writes("Lsample/Entry;->clicks:I")
        }
    }
}
val method = rows.requireUnique("target").resolveMethod(loader)
```

`requireUnique` 在规则不存在、零命中或多命中时抛出异常。`resolveMethod` 按声明类、方法名、参数及返回类型匹配普通方法，保留原有访问权限，不解析构造器。扫描本身不加载目标类。

## SQL 范围

```sql
SELECT descriptor FROM methods
WHERE proto='(I)Ljava/lang/String;' AND public=true AND static=false
  AND delegates=true AND extends='Lsample/Page;'
```

```sql
SELECT DISTINCT method FROM method_calls
WHERE callee IN (
    SELECT method FROM method_strings WHERE value='预约成功🌟'
)
```

```kotlin
val matches = db.query("SELECT descriptor FROM classes WHERE extends='Lsample/Page;'")
```

每次 `query` 接收一条 `SELECT`，返回已排序的描述符列表。`DISTINCT` 可省略。关键字忽略大小写，文本使用单引号，内部单引号写两次。仅支持等值条件、AND 和下表中的方法子查询，最多嵌套四层。不支持任意 JOIN、OR、聚合、LIMIT 或写入。

| 投影和表 | 可用条件 |
| --- | --- |
| `descriptor FROM classes` | `descriptor`、`public`、`extends` |
| `descriptor FROM fields` | 以上条件，以及 `class_descriptor`、`name`、`static`、`field_type` |
| `descriptor FROM methods` | `descriptor`、`class_descriptor`、`name`、`public`、`static`、`extends`、`proto`、`param_count`、`param_descriptors`、`return_descriptor` 和下列方法体条件 |
| `method FROM method_strings` | `value='文本'`，等同于按 `uses_string` 查找 |
| `method FROM method_calls` | `callee='完整方法描述符'` 或 `callee IN (SELECT ...)` |

- `extends` 沿输入中已知的父类链向上查找。父类本身不算子类，暂不遍历接口。
- `proto` 是完整原型，如 `(I)Ljava/lang/String;`。`param_descriptors` 只含括号及参数，如 `(I)`。SQL 中的类和类型使用 DEX 描述符。
- `uses_string`、`contains_string` 匹配方法体中直接加载的非空字符串。静态字段初值或运行时拼接的文本不会自动解析。
- `reads` 和 `writes` 匹配字段访问，`calls` 匹配指令引用的方法，也支持 `calls IN (SELECT ...)`。不会展开虚分派、反射调用或 `invoke-custom`。
- `number` 匹配 `const` 系列指令的有符号整数值，`opcodes='71 0c'` 匹配相邻的操作码，跳过数组和 switch 数据区。
- `delegates=true` 要求方法中存在一次调用，其声明类不同、原型相同。这项筛选不能证明参数或返回值如何传递。

## 批量扫描和内存

尽量把同一批独立规则放入一次 `batch`。重复调用 `findMethod` 或 `query` 会各自启动一次扫描。

1. 按声明类、原型、方法名、参数和返回类型对结构规则分组。没有字符串的规则可以独立运行。
2. 同批字符串条件共用 Aho–Corasick 匹配器。每个 DEX 单独建立字符串和引用编号映射，同一方法体在本轮最多解码一次。
3. 子查询先收集目标描述符，再在调用方所在的 DEX 内匹配引用。嵌套查询会增加扫描轮数。父类表只在使用 `extends` 时保留。
4. 每个工作线程按需读取一个 DEX，处理完成后释放输入缓冲区。结果按规则 ID 返回，ID 不得重复。单批允许 1 到 8,192 条顶层查询。

```kotlin
val options = ScanOptions(
    threads = 2,
    maxDexMiB = 64,
    maxHits = 100_000,
    cacheDir = null,
)
DexSqlBridge.open(context.applicationInfo, options).use { db ->
    // 在此处发起批量查询
}
```

上面是默认值。线程数范围为 1 到 8。`maxDexMiB` 限制同一次扫描中同时解压的 DEX 字节总量，范围为 1 到 1,024 MiB。进程内存还包括 ZIP 目录、索引、候选集、父类表、JNI 和运行时开销。单个 DEX 超出预算，或同一层查询的总候选数在继承关系过滤前超过 `maxHits`，整批将报错。重复声明造成匹配冲突也会报错。建议先收紧条件，内存紧张时可把线程数降至 1。

缓存默认关闭。可以传入 `cacheDir = File(context.cacheDir, "dexsql")`，仅使用应用自己的私有目录。缓存键包含格式版本、扫描选项、按顺序排列的完整文件内容和查询文本。命中时仍会读取输入文件计算 SHA-256。单个缓存文件最多 8 MiB，校验失败时重新扫描，写入失败时仍返回本次结果。调用方负责缓存目录的总量管理。请保持扫描期间的输入文件不变。

## 构建与验证

在 macOS 或 Linux 上准备 JDK 21 或 25、Python 3、Rust stable 和 Android SDK，并设置 `JAVA_HOME`、`ANDROID_HOME`。默认使用 NDK 28.2.13676358，可通过 `ANDROID_NDK_HOME` 指定安装目录。

```sh
"$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" \
    "platforms;android-36" "build-tools;37.0.0" "ndk;28.2.13676358"
rustup target add aarch64-linux-android x86_64-linux-android
./gradlew :library:assembleRelease
python3 scripts/check_aar.py
```

Rust 和 Kotlin 测试通过 javac 和 D8 生成多 DEX 样本。仓库内不保存第三方 APK。

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
./gradlew :library:check :library:assembleDebugAndroidTest
cargo run --locked --release --example query -- target/fixtures/sample.apk \
    "SELECT descriptor FROM methods WHERE name='post'"
```

在已启动的测试模拟器上运行 [Android 测试](library/src/androidTest/kotlin/io/github/aspshijiu/dexsql/DeviceTest.kt) 时，使用目标模拟器的序列号。测试 APK 会扫描自身、校验唯一性、反射绑定并重复读取缓存。

```sh
adb -s "$SERIAL" install -r -t library/build/outputs/apk/androidTest/debug/library-debug-androidTest.apk
adb -s "$SERIAL" shell am instrument -w \
    -e class 'io.github.aspshijiu.dexsql.DeviceTest#scanInstalledPackageAndBind' \
    io.github.aspshijiu.dexsql.test/androidx.test.runner.AndroidJUnitRunner
```

## 当前边界

- 输入支持标准小端 DEX 035、037 至 040，以及 APK 根目录中的 `classes.dex` 和 `classesN.dex`。支持 ZIP 存储和 Deflate，允许编号不连续。没有 DEX 的资源拆分包可与基础包一同传入。
- 仅处理调用方可读的静态文件。暂不支持 DEX 041 容器、Compact DEX、从 ClassLoader 自动发现内存 DEX 或自动合并热补丁。请使用可信输入，解析器不提供完整的 DEX 合法性验证。
- 本项目独立实现，设计参考 [DexKit](https://github.com/LuckyPray/DexKit)、[dexsql-release](https://github.com/LSPosed/dexsql-release)、[dexsql](https://github.com/Ujhhgtg/dexsql) 和 [dexsql-rs](https://github.com/Ujhhgtg/dexsql-rs)。API 和 SQL 方言以本仓库为准。
