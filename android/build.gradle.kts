plugins {
    id("com.android.library") version "9.4.1"
}

android {
    namespace = "io.github.aiostreams.renderer"
    compileSdk = 37
    compileSdkMinor = 2
    defaultConfig {
        minSdk = 24
        consumerProguardFiles("consumer-rules.pro")
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    // Stripped by scripts/android.mjs, which leaves this without a need for the NDK.
    packaging.jniLibs.keepDebugSymbols += "**/*.so"
}
