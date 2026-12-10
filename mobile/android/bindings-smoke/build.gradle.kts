// Runs the generated Kotlin bindings on the desktop JVM against the host build of
// libpremiere_ffi (target/debug, built by scripts/gen-bindings.sh):
//   ./gradlew :bindings-smoke:run
// Exercises the same API the app uses (import, AI draft offline, prompt, preview,
// export session, config, a Kotlin VideoFrameProvider). No network, no API keys.
plugins {
    id("org.jetbrains.kotlin.jvm")
    application
}

val cargoTarget = System.getenv("CARGO_TARGET_DIR")?.let { file(it) } ?: rootDir.resolve("../../target")


sourceSets["main"].kotlin.srcDir("../generated")

dependencies {
    implementation("net.java.dev.jna:jna:5.15.0")
}

application {
    mainClass.set("SmokeKt")
    applicationDefaultJvmArgs = listOf("-Djna.library.path=${cargoTarget.resolve("debug").absolutePath}")
}
