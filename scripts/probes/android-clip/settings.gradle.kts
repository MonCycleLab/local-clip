// T0 probe ④ (docs/v0.5.0/plan.md §11): an image written to the clipboard
// as a FileProvider URI by one app (writer) can be read by another (reader).
// Built and run on the CI emulator by scripts/probes/run_android_probes.sh.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "LocalClipClipProbe"
include(":writer", ":reader")
