plugins {
    id("com.android.application") version "9.2.1"
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.10"
}

android {
    namespace = "org.lyris.client"
    compileSdk = 37
    buildToolsVersion = "37.0.0"
    defaultConfig {
        applicationId = "org.lyris.client"
        minSdk = 29
        targetSdk = 37
        versionCode = 40
        versionName = "0.4.6"
        ndk { abiFilters += "arm64-v8a" }
    }
    buildTypes {
        getByName("release") {
            // Compose and the icon library include many unused entry points.
            // Keep the compiler defaults for manifest and platform callbacks.
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    packaging.jniLibs {
        useLegacyPackaging = true
        keepDebugSymbols += listOf("**/liblyris.so", "**/libbpf2socks.so")
    }
    testOptions {
        unitTests.isIncludeAndroidResources = true
        unitTests.all {
            it.systemProperty("robolectric.dependency.repo.url",
                System.getenv("LYRIS_ROBOLECTRIC_REPO") ?: "https://repo.maven.apache.org/maven2")
            it.maxHeapSize = "2500m"
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    val bom = platform("androidx.compose:compose-bom:2026.02.01")
    implementation(bom)
    implementation("androidx.activity:activity-compose:1.12.4")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended:1.7.8")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.10.0")
    implementation("androidx.core:core-ktx:1.17.0")
    implementation("com.google.zxing:core:3.5.4")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20250517")
    testImplementation("org.robolectric:robolectric:4.18.1")
    testImplementation("androidx.test:core:1.7.0")
    testImplementation("androidx.test.espresso:espresso-core:3.7.0")
    testImplementation("androidx.test.ext:junit:1.3.0")
    testImplementation(bom)
    testImplementation("androidx.compose.ui:ui-test-junit4")
}

// Rust emits a PIE executable. Android installs extractable native binaries from
// lib/<abi>/lib*.so into its immutable native library directory.
val core = providers.gradleProperty("lyrisCore")
    .orElse(rootProject.file("../../target/aarch64-linux-android/release/lyris").absolutePath)
val nativeDir = layout.buildDirectory.dir("generated/lyris/jniLibs")
val stageCore by tasks.registering(Sync::class) {
    from(core) { rename { "liblyris.so" } }
    from(rootProject.file("build/bridge/libbpf2socks.so"))
    into(nativeDir.map { it.dir("arm64-v8a") })
}
android.sourceSets.getByName("main").jniLibs.directories.add(nativeDir.get().asFile.path)
tasks.configureEach {
    if (name.startsWith("merge") && name.endsWith("JniLibFolders")) dependsOn(stageCore)
    if (name in listOf("packageDebug", "packageRelease", "packageReleaseBundle", "packageDebugBundle")) {
        doFirst {
            check(rootProject.file("build/bridge/libbpf2socks.so").isFile &&
                rootProject.file("build/bridge/bpf2socks-source.tar.gz").isFile) { "Run scripts/build-bridge.sh first" }
            val binary = file(core.get())
            check(binary.isFile) { "Build the ARM64 Lyris core first (see README.md)." }
            val magic = binary.inputStream().use { it.readNBytes(20) }
            check(magic.size == 20 && magic.take(4) == listOf<Byte>(127, 69, 76, 70) &&
                magic[4].toInt() == 2 && magic[16].toInt() == 3 && magic[18].toUByte().toInt() == 183) {
                "Expected an AArch64 position-independent ELF executable."
            }
        }
    }
}

val bridgeAssets = layout.buildDirectory.dir("generated/lyris/bridge")
val stageBridge by tasks.registering(Sync::class) {
    from(rootProject.file("build/bridge/bpf2socks-source.tar.gz"))
    into(bridgeAssets)
}
android.sourceSets.getByName("main").assets.directories.add(bridgeAssets.get().asFile.path)
tasks.configureEach {
    if (name.endsWith("Assets") || name.contains("lint", ignoreCase = true)) dependsOn(stageBridge)
}

// Preserve all sources, license notices and indexes as one independent data set.
val offlineAssets = layout.buildDirectory.dir("generated/lyris/assets")
val stageMainland by tasks.registering(Sync::class) {
    from(rootProject.file("../../rules/mainland"))
    into(offlineAssets.map { it.dir("rules/mainland") })
}
android.sourceSets.getByName("main").assets.directories.add(offlineAssets.get().asFile.path)
tasks.configureEach {
    if (name.startsWith("merge") && name.endsWith("Assets")) dependsOn(stageMainland)
    // Variant lint models read generated assets independently of mergeAssets.
    if (name.contains("lint", ignoreCase = true)) dependsOn(stageMainland, stageCore)
}
