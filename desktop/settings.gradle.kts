// NestGallery for Windows: a build of its own (no Android SDK needed) that compiles the phone app's sources, see build.gradle.kts.
pluginManagement { repositories { google(); mavenCentral(); gradlePluginPortal() } }
dependencyResolutionManagement { repositories { google(); mavenCentral() } }
rootProject.name = "NestGalleryDesktop"
