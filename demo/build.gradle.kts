plugins {
    id("com.android.application") version "9.5.1"
}

android {
    namespace = "io.github.aspshijiu.dexsql.demo"
    compileSdk = 36
    defaultConfig {
        minSdk = 26
        targetSdk = 36
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation(project(":library"))
}
