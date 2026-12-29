plugins {
    id("com.android.library") version "9.5.1"
}

val nativeOut = layout.buildDirectory.dir("generated/rust/jniLibs")
val rustInputs = rootProject.fileTree("src") { include("**/*.rs") }
val nativeAndroid = tasks.register<Exec>("nativeAndroid") {
    workingDir(rootDir)
    inputs.files(rustInputs, rootProject.files("Cargo.toml", "Cargo.lock", "scripts/android.sh"))
    outputs.dir(nativeOut)
    environment("ANDROID_HOME", androidComponents.sdkComponents.sdkDirectory.get().asFile.absolutePath)
    commandLine("bash", "scripts/android.sh", nativeOut.get().asFile.absolutePath)
}

val nativeHost = tasks.register<Exec>("nativeHost") {
    workingDir(rootDir)
    commandLine("cargo", "build", "--locked")
}

val fixtures = tasks.register<Exec>("fixtures") {
    workingDir(rootDir)
    inputs.dir(rootProject.file("tests/fixture"))
    inputs.file(rootProject.file("scripts/fixtures.sh"))
    environment("ANDROID_HOME", androidComponents.sdkComponents.sdkDirectory.get().asFile.absolutePath)
    outputs.dir(rootProject.file("target/fixtures"))
    commandLine("bash", "scripts/fixtures.sh")
}

android {
    namespace = "io.github.aspshijiu.dexsql"
    compileSdk = 36
    defaultConfig {
        minSdk = 26
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        consumerProguardFiles("consumer-rules.pro")
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets["main"].jniLibs.srcDir(nativeOut.get().asFile)
    sourceSets["test"].java.srcDir(rootProject.file("tests/fixture"))
}
tasks.named("preBuild") { dependsOn(nativeAndroid) }
tasks.withType<Test>().configureEach {
    dependsOn(nativeHost, fixtures)
    jvmArgs("--enable-native-access=ALL-UNNAMED")
    systemProperty("java.library.path", rootProject.file("target/debug").absolutePath)
    systemProperty("fixtures", rootProject.file("target/fixtures").absolutePath)
    inputs.dir(rootProject.file("target/fixtures"))
    inputs.files(rustInputs)
}
dependencies {
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
}
