import java.net.URI
import java.security.MessageDigest
import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.gradle.api.tasks.Copy
import org.gradle.api.tasks.Exec
import org.gradle.api.tasks.Sync
import org.gradle.api.tasks.bundling.Jar
import org.gradle.api.tasks.bundling.Zip
import org.gradle.api.tasks.compile.JavaCompile
import org.gradle.jvm.toolchain.JavaLanguageVersion
import org.gradle.jvm.toolchain.JavaToolchainService

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

val releaseConfig = Properties().apply {
    rootProject.file("release-config.properties").inputStream().use(::load)
}

/** The root edition's version; the frontend APK, module.prop and the daemon carry it. */
val productVersionName = providers.gradleProperty("droidbridgeVersionName").get()
val productVersionCode = providers.gradleProperty("droidbridgeVersionCode").get().toInt()
val rustWorkspaceVersion = Regex("""(?m)^version = "([^"]+)"""")
    .find(rootProject.file("rust/Cargo.toml").readText())
    ?.groupValues
    ?.get(1)
check(rustWorkspaceVersion == productVersionName) {
    "rust/Cargo.toml version $rustWorkspaceVersion does not carry the product version $productVersionName"
}

fun quoted(value: String): String = "\"" + value.replace("\\", "\\\\").replace("\"", "\\\"") + "\""

android {
    namespace = "com.droidbridge.root"
    compileSdk = 37
    buildToolsVersion = "36.0.0"
    // The module's daemon is built with this NDK.
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "com.droidbridge.root"
        minSdk = 33
        targetSdk = 37
        versionCode = productVersionCode
        versionName = productVersionName
        buildConfigField("String", "GITHUB_OWNER", quoted(releaseConfig.getProperty("github_owner")))
        buildConfigField("String", "GITHUB_REPO", quoted(releaseConfig.getProperty("github_repo")))
        // The module that installs this App is arm64-only.
        ndk {
            abiFilters += "arm64-v8a"
        }
    }

    buildTypes {
        debug {
            applicationIdSuffix = ".debug"
        }
        release {
            isMinifyEnabled = false
            isShrinkResources = false
        }
    }

    buildFeatures {
        aidl = true
        buildConfig = true
        compose = true
    }

    androidResources {
        generateLocaleConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets.named("main") {
        assets.srcDir(layout.buildDirectory.dir("generated/productInfoAssets").get().asFile)
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

dependencies {
    implementation(project(":ui-common"))
    implementation(libs.navigation3.runtime)
    implementation(libs.navigation3.ui)
    implementation(libs.lifecycle.viewmodel.navigation3)

    debugImplementation(libs.compose.ui.tooling)

    testImplementation(libs.junit4)
}

// Licenses and third-party notices ship from the same provenance the release checks use.
val copyProductInfoAssets by tasks.registering(Copy::class) {
    from(rootProject.file("tools/third-party-direct.tsv"))
    from(rootProject.file("THIRD_PARTY_NOTICES.txt"))
    into(layout.buildDirectory.dir("generated/productInfoAssets"))
}

tasks.named("preBuild").configure { dependsOn(copyProductInfoAssets) }

val sdkPath = androidComponents.sdkComponents.sdkDirectory.get().asFile
val ndkPath = androidComponents.sdkComponents.ndkDirectory.get().asFile.absolutePath

val d8 = sdkPath.resolve("build-tools/36.0.0").resolve(
    if (System.getProperty("os.name").startsWith("Windows")) "d8.bat" else "d8",
)

val helperCommonSources = rootProject.file("magisk/framework-src/common")
val java17Compiler = extensions.getByType(JavaToolchainService::class.java).compilerFor {
    languageVersion.set(JavaLanguageVersion.of(17))
}
val helperJars = (33..37).associateWith { api ->
    val classesDirectory = layout.buildDirectory.dir("generated/magiskFramework/api$api/classes")
    val compileHelper = tasks.register<JavaCompile>("compileMagiskFrameworkApi$api") {
        val stubs = rootProject.file("magisk/framework-stubs/api$api")
        source(
            fileTree(helperCommonSources) { include("**/*.java") },
            fileTree(rootProject.file("magisk/framework-src/api$api")) { include("**/*.java") },
        )
        inputs.dir(stubs)
        // From 37 on, a platform's package carries its minor version.
        val platform = if (api >= 37) "$api.0" else "$api"
        classpath = files(sdkPath.resolve("platforms/android-$platform/android.jar"))
        options.sourcepath = files(stubs)
        options.compilerArgs.add("-implicit:none")
        destinationDirectory.set(classesDirectory)
        javaCompiler.set(java17Compiler)
        sourceCompatibility = "17"
        targetCompatibility = "17"
        options.encoding = "UTF-8"
    }
    val classesJarDirectory = layout.buildDirectory.dir("generated/magiskFramework/api$api")
    val classesJar = classesJarDirectory.map { it.file("classes.jar") }
    val jarHelper = tasks.register<Jar>("jarMagiskFrameworkApi$api") {
        dependsOn(compileHelper)
        from(classesDirectory)
        archiveFileName.set("classes.jar")
        destinationDirectory.set(classesJarDirectory)
    }
    val dexDirectory = layout.buildDirectory.dir("generated/magiskFramework/api$api/dex")
    val dexHelper = tasks.register<Exec>("dexMagiskFrameworkApi$api") {
        dependsOn(jarHelper)
        inputs.file(classesJar)
        outputs.dir(dexDirectory)
        commandLine(
            d8.absolutePath,
            "--min-api", "33",
            "--output", dexDirectory.get().asFile.absolutePath,
            classesJar.get().asFile.absolutePath,
        )
    }
    tasks.register<Zip>("packageMagiskFrameworkApi$api") {
        dependsOn(dexHelper)
        from(dexDirectory.map { it.file("classes.dex") })
        archiveFileName.set("droidbridge-framework-api$api.jar")
        destinationDirectory.set(layout.buildDirectory.dir("generated/magiskFramework/jars"))
    }
}

val goExecutable = sequenceOf(
    System.getenv("GO_BIN"),
    "C:\\Program Files\\Go\\bin\\go.exe",
).filterNotNull().firstOrNull { file(it).isFile } ?: "go"
val tsnetBuildTags = "ts_omit_aws,ts_omit_bird,ts_omit_c2n,ts_omit_captiveportal,ts_omit_capture,ts_omit_cliconndiag,ts_omit_clientmetrics,ts_omit_clientupdate,ts_omit_cloud,ts_omit_colorable,ts_omit_completion,ts_omit_dbus,ts_omit_debug,ts_omit_desktop_sessions,ts_omit_doctor,ts_omit_drive,ts_omit_flashappliance,ts_omit_iptables,ts_omit_kube,ts_omit_logtail,ts_omit_netlog,ts_omit_networkmanager,ts_omit_osrouter,ts_omit_portlist,ts_omit_posture,ts_omit_qrcodes,ts_omit_relayserver,ts_omit_resolved,ts_omit_runtimemetrics,ts_omit_sdnotify,ts_omit_ssh,ts_omit_synology,ts_omit_syslog,ts_omit_syspolicy,ts_omit_systray,ts_omit_taildrop,ts_omit_tailnetlock,ts_omit_tap,ts_omit_tpm,ts_omit_usermetrics,ts_omit_wakeonlan,ts_omit_webbrowser,ts_omit_webclient"
val tsnetBinary = layout.buildDirectory.file("generated/tsnet/arm64-v8a/droidbridge-tsnet")
val buildMagiskTsnet by tasks.registering(Exec::class) {
    workingDir(rootProject.file("go/tsnet-helper"))
    inputs.files(rootProject.fileTree("go/tsnet-helper") { include("**/*.go", "go.mod", "go.sum") })
    val outFile = tsnetBinary.get().asFile
    outputs.file(tsnetBinary)
    doFirst { outFile.parentFile.mkdirs() }
    // No VCS stamp: the binary must depend only on the declared inputs, or an up-to-date
    // check reuses one that names an earlier commit.
    commandLine(
        goExecutable, "build", "-mod=readonly", "-trimpath", "-buildvcs=false",
        "-tags", tsnetBuildTags,
        "-ldflags=-s -w -buildid=",
        "-o", outFile.absolutePath,
        ".",
    )
    environment("CGO_ENABLED", "0")
    // Use GOOS=linux so Tailscale includes ipn/localapi/cert.go for Funnel/TLS certificates.
    environment("GOOS", "linux")
    environment("GOARCH", "arm64")
    environment("TZ", "UTC")
}

/** The official, unmodified program of the release that `gradle/cloudflared.properties` names. */
val cloudflaredRelease = Properties().apply {
    rootProject.file("gradle/cloudflared.properties").inputStream().use(::load)
}
val cloudflaredBinary = layout.buildDirectory.file("generated/cloudflared/cloudflared")
val fetchCloudflared by tasks.registering {
    val version = cloudflaredRelease.getProperty("version")
    val sha256 = cloudflaredRelease.getProperty("sha256")
    val output = cloudflaredBinary
    inputs.property("sha256", sha256)
    outputs.file(output)
    doLast {
        val bytes = URI("https://github.com/cloudflare/cloudflared/releases/download/$version/cloudflared-linux-arm64")
            .toURL().openStream().use { it.readBytes() }
        val found = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
        check(found == sha256) { "cloudflared $version has SHA-256 $found, not $sha256" }
        output.get().asFile.writeBytes(bytes)
    }
}

/**
 * The module of one build identity. The debug module carries this build's debug frontend; the
 * stable module is staged without it, because the release tooling adds the frontend only once
 * it is signed.
 */
fun registerMagiskModule(variant: String, debugModule: Boolean) {
    val capitalized = variant.replaceFirstChar(Char::uppercase)
    val rustTarget = layout.buildDirectory.dir("generated/magiskRust/$variant")
    val rustTargetPath = rustTarget.get().asFile.absolutePath
    val buildRust = tasks.register<Exec>("build${capitalized}MagiskRust") {
        workingDir(rootProject.file("rust"))
        inputs.files(rootProject.fileTree("rust/crates") { include("**/*.rs", "**/Cargo.toml") })
        inputs.files(rootProject.file("rust/Cargo.toml"), rootProject.file("rust/Cargo.lock"))
        outputs.dir(rustTarget)
        val features = if (debugModule) listOf("--features", "daemon/debug-module") else emptyList()
        commandLine(
            listOf(
                "cargo", "ndk", "-t", "arm64-v8a", "--platform", "33", "build", "--locked", "--release",
                "-p", "daemon", "-p", "supervisor", "-p", "app_native", "--bins",
            ) + features,
        )
        environment("ANDROID_NDK_HOME", ndkPath)
        environment("ANDROID_NDK_ROOT", ndkPath)
        environment("CARGO_TARGET_DIR", rustTargetPath)
    }
    val staging = layout.buildDirectory.dir("generated/magiskModule/$variant")
    val stampedVersionName = productVersionName
    val stampedVersionCode = productVersionCode
    val frontendPackage = if (debugModule) "com.droidbridge.root.debug" else "com.droidbridge.root"
    val stageModule = tasks.register<Sync>("stage${capitalized}MagiskModule") {
        dependsOn(buildRust, buildMagiskTsnet, fetchCloudflared)
        dependsOn(helperJars.values)
        from(rootProject.file("magisk")) {
            exclude("framework-src/**")
            exclude("framework-stubs/**")
            if (debugModule) exclude("module.prop")
        }
        from(rootProject.file("THIRD_PARTY_NOTICES.txt"))
        from(rustTarget.map { it.file("aarch64-linux-android/release/droidbridge-supervisor") }) {
            into("bin")
        }
        from(rustTarget.map { it.file("aarch64-linux-android/release/droidbridged") }) {
            into("bin")
        }
        from(rustTarget.map { it.file("aarch64-linux-android/release/droidbridge_exec_guard") }) {
            into("bin")
            rename { "droidbridge-exec-guard" }
        }
        from(tsnetBinary) {
            into("bin")
        }
        from(cloudflaredBinary) {
            into("bin")
        }
        helperJars.forEach { (api, task) ->
            from(task.flatMap { it.archiveFile }) {
                into("framework")
                rename { "droidbridge-framework-api$api.jar" }
            }
        }
        if (debugModule) {
            dependsOn("assembleDebug")
            from(layout.buildDirectory.file("outputs/apk/debug/root-frontend-debug.apk")) {
                rename { "frontend.apk" }
            }
        }
        into(staging)
        val template = rootProject.file("magisk/module.prop")
        doLast {
            // The staged module.prop carries the one product version, written with LF endings
            // because the module ZIP is byte-checked and its scripts are LF-only.
            val lines = if (debugModule) {
                listOf(
                    "id=droidbridge_debug",
                    "name=DroidBridge Debug",
                    "version=",
                    "versionCode=",
                    "author=DroidBridge",
                    "description=DroidBridge debug root backend",
                )
            } else {
                template.readLines()
            }
            val stamped = lines.map { line ->
                when {
                    line.startsWith("version=") -> "version=$stampedVersionName"
                    line.startsWith("versionCode=") -> "versionCode=$stampedVersionCode"
                    else -> line
                }
            }
            staging.get().file("module.prop").asFile
                .writeText(stamped.joinToString("\n", postfix = "\n"))
            staging.get().file("frontend.package").asFile.writeText("$frontendPackage\n")
        }
    }
    tasks.register<Zip>("assemble${capitalized}MagiskModule") {
        dependsOn(stageModule)
        from(staging)
        archiveFileName.set("droidbridge-$variant-magisk.zip")
        destinationDirectory.set(layout.buildDirectory.dir("outputs/magisk"))
    }
}

registerMagiskModule("stable", false)
registerMagiskModule("debug", true)
