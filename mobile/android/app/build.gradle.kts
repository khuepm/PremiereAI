plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Inputs produced before Gradle runs (see docs/mobile.md):
//   cargo ndk ... -o mobile/android/app/src/main/jniLibs build -p premiere-ffi --release
//   scripts/gen-bindings.sh   -> mobile/android/generated/uniffi/premiere_ffi/premiere_ffi.kt
val generatedBindings = file("../generated/uniffi/premiere_ffi/premiere_ffi.kt")
val jniLibsDir = file("src/main/jniLibs")

android {
    namespace = "ai.premiere.app"
    compileSdk = 35

    defaultConfig {
        applicationId = "ai.premiere.app"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

    sourceSets["main"].apply {
        java.srcDir("../generated")
        jniLibs.srcDir("src/main/jniLibs")
    }

    buildFeatures { compose = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
}

tasks.named("preBuild") {
    doFirst {
        check(generatedBindings.isFile) {
            "Missing $generatedBindings: run scripts/gen-bindings.sh (see docs/mobile.md)"
        }
        check(jniLibsDir.walkTopDown().any { it.name == "libpremiere_ffi.so" }) {
            "Missing libpremiere_ffi.so in $jniLibsDir: run scripts/build-android.sh (see docs/mobile.md)"
        }
    }
}

dependencies {
    // The generated bindings reach libpremiere_ffi.so through JNA (the @aar variant bundles libjnidispatch).
    implementation("net.java.dev.jna:jna:5.15.0@aar")

    implementation(platform("androidx.compose:compose-bom:2024.12.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-core")
    implementation("androidx.activity:activity-compose:1.9.3")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.8.7")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.8.7")
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.9.0")
}
