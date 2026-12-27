import org.jetbrains.compose.desktop.application.dsl.TargetFormat

plugins {
    kotlin("jvm") version "2.2.0"
    id("org.jetbrains.kotlin.plugin.compose") version "2.2.0"
    id("org.jetbrains.compose") version "1.9.3"
}

val app = file("../app/src/main")
val pkg = "com/nestgallery/viewer"

/**
 * The phone app's own sources, minus the files that are Android through and through; each of those has a Windows
 * version at the same path under src/main/kotlin. The android.* / coil.* / libvlc classes the shared files still use
 * are small stand-ins under src/main/kotlin/android, coil, org/videolan.
 */
val sharedSources by tasks.registering(Sync::class) {
    from(app.resolve("java")) {
        exclude(
            "$pkg/MainActivity.kt",
            "$pkg/data/MediaLibrary.kt", "$pkg/data/MediaThumbs.kt", "$pkg/data/PlayerFactory.kt",
            "$pkg/data/VlcPlayerController.kt", "$pkg/data/rpa/RpaFetcher.kt",
            "$pkg/data/face/FaceScanService.kt", "$pkg/data/nsfw/NsfwScanService.kt", "$pkg/data/nsfw/NsfwBackend.kt",
            "$pkg/data/PlatformFeatures.kt",
            "$pkg/ui/PickMode.kt", "$pkg/ui/PickerFavorites.kt", "$pkg/ui/AboutScreen.kt", "$pkg/ui/SettingsScreen.kt",
            "$pkg/ui/gallery/Thumbnail.kt", "$pkg/ui/files/Share.kt", "$pkg/ui/theme/Theme.kt"
        )
    }
    into(layout.buildDirectory.dir("shared"))
}

val buildInfo by tasks.registering {
    val branch = System.getenv("GITHUB_REF_NAME")?.takeIf { it.isNotBlank() }
        ?: providers.exec { commandLine("git", "rev-parse", "--abbrev-ref", "HEAD"); isIgnoreExitValue = true }.standardOutput.asText.get().trim()
    val run = System.getenv("GITHUB_RUN_NUMBER")?.takeIf { it.isNotBlank() } ?: "local"
    val out = layout.buildDirectory.dir("buildinfo")
    inputs.property("branch", branch); inputs.property("run", run)
    outputs.dir(out)
    doLast {
        val f = out.get().file("$pkg/BuildConfig.kt").asFile
        f.parentFile.mkdirs()
        f.writeText(
            """
            package com.nestgallery.viewer
            object BuildConfig {
                const val BUILD_BRANCH = "${branch.replace("\"", "")}"
                const val BUILD_NUMBER = "$run"
                const val VERSION_NAME = "1.0"
                const val BUILD_TYPE = "release"
                const val REPO_URL = "https://github.com/DarkGooner/NestGallery"
            }
            """.trimIndent()
        )
    }
}

kotlin {
    jvmToolchain(21)
    sourceSets.main { kotlin.srcDir(sharedSources); kotlin.srcDir(buildInfo) }
}

dependencies {
    implementation(compose.desktop.windows_x64)
    if (System.getProperty("os.name").startsWith("Linux")) implementation(compose.desktop.linux_x64)
    implementation(compose.material3)
    implementation(compose.materialIconsExtended)
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-swing:1.10.2")
    implementation("org.jetbrains.androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("org.xerial:sqlite-jdbc:3.50.3.0")
    implementation("net.java.dev.jna:jna-platform:5.17.0")
    implementation("org.json:json:20250517")
    implementation("com.drewnoakes:metadata-extractor:2.19.0")
    implementation("com.microsoft.onnxruntime:onnxruntime:1.22.0")
    implementation("org.slf4j:slf4j-nop:2.0.17")
    testImplementation("junit:junit:4.13.2")
}

compose.desktop {
    application {
        mainClass = "com.nestgallery.viewer.MainKt"
        jvmArgs += listOf("-Xmx3g", "-XX:+UseG1GC", "-Dfile.encoding=UTF-8", "--enable-native-access=ALL-UNNAMED")
        nativeDistributions {
            targetFormats(TargetFormat.Msi)
            packageName = "NestGallery"
            packageVersion = "1.0.0"
            modules("java.sql", "java.naming", "java.net.http", "jdk.unsupported", "jdk.accessibility")
            appResourcesRootDir.set(layout.buildDirectory.dir("appres"))
            windows { iconFile.set(file("packaging/NestGallery.ico")) }
        }
    }
}

/** What ships beside the program (`compose.application.resources.dir`): models, server scripts; VLC is added by CI. */
val appResources by tasks.registering(Sync::class) {
    into(layout.buildDirectory.dir("appres"))
    from(app.resolve("assets")) {
        into("common/assets")
        exclude("nudenet_320n_qdq.onnx")
    }
    from("../tools/nvidia-server") { into("common/nvidia-server"); include("*.py", "*.ps1"); exclude("models/**", ".venv/**") }
    from("vlc") { into("windows/vlc") }
    preserve { include("windows/vlc/**") }
}
tasks.matching { it.name == "prepareAppResources" }.configureEach { dependsOn(appResources) }

// The phone app's unit tests also run against this build (its database, path and image stand-ins).
kotlin.sourceSets.test { kotlin.srcDir("../app/src/test/java"); resources.srcDir("../app/src/test/resources") }

tasks.withType<Test>().configureEach {
    workingDir = file("../app")             // the tests look for src/main/assets
    environment("NESTGALLERY_HOME", layout.buildDirectory.dir("test-home").get().asFile.path)
}

tasks.withType<JavaExec>().configureEach { providers.gradleProperty("appArgs").orNull?.let { args(it.split(" ")) } }
