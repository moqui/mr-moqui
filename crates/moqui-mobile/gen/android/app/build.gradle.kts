import java.util.Properties
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("rust")
}

// Firebase Cloud Messaging (native push, plans/archive/Mobile-Desktop.md MD6 MT2) only when the Firebase project's
// google-services.json is here: its plugin, its library and src/fcm (PushService) are then in the build. Without it
// the app builds and runs with push off (Push.kt asks for FcmPush by name), and no Firebase class is in it.
val fcm = file("google-services.json").exists()
if (fcm) {
    apply(plugin = "com.google.gms.google-services")
}

val tauriProperties = Properties().apply {
    val propFile = file("tauri.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

// The release signing key (the Play upload key), from the environment `./moq android build --release` passes on:
// MOQUI_ANDROID_KEYSTORE (a .jks or .p12), MOQUI_ANDROID_KEYSTORE_PASSWORD, MOQUI_ANDROID_KEY_ALIAS and
// MOQUI_ANDROID_KEY_PASSWORD (the store's password when not set). Without a keystore the release build is unsigned.
val releaseKeystore = System.getenv("MOQUI_ANDROID_KEYSTORE")?.takeIf { it.isNotBlank() }

// Another app from the same code, installed beside this one (crates/moqui-mobile/README.md "Another app"):
// MOQUI_ANDROID_APP_ID its application id, MOQUI_ANDROID_APP_LABEL its name under the icon, and MOQUI_ANDROID_RES a res
// folder whose files take the place of this app's (mipmap-*/ic_launcher*.png: its icon). The Kotlin package and the
// Tauri identifier stay org.moqui.mobile.
fun buildEnv(name: String) = System.getenv(name)?.takeIf { it.isNotBlank() }
val appId = buildEnv("MOQUI_ANDROID_APP_ID") ?: "org.moqui.mobile"
val appLabel = buildEnv("MOQUI_ANDROID_APP_LABEL")
val appRes = buildEnv("MOQUI_ANDROID_RES")
// MOQUI_ANDROID_EXTENSION: a directory with native code and assets of the build's own (README "A native extension");
// src/noExtension's ShellExtension, which does nothing, without it.
val shellExtension = buildEnv("MOQUI_ANDROID_EXTENSION")?.let { file(it) }
// MOQUI_ANDROID_CALLS=false: an app built from this code without calls (a map, say) asks for nothing calls need at
// sign-in (MainActivity.askForCallsOnce); the microphone is then asked only by the feature that uses it.
val calls = buildEnv("MOQUI_ANDROID_CALLS")?.lowercase() != "false"
// The phone APK (`./moq android build --phone`, plans/archive/Comms-Messaging2.md §2): the default APK's id, which the sim-sms
// library's manifest names in its <queries> (defaultAppId), so the phone APK sees a default APK installed beside it and
// says to remove it (notifications would come twice). Unused by a build without the library.
val defaultAppId = buildEnv("MOQUI_ANDROID_DEFAULT_APP_ID") ?: "org.moqui.mobile"
// The shell's own telemetry (Measure.kt, docs/ui/Mobile-Client.md "Telemetry"): MOQUI_ANDROID_TELEMETRY_KEY the ingest
// key of the app's source on the receiver (Monitor > Settings), none by default, so nothing is sent; and
// MOQUI_ANDROID_TELEMETRY_ENDPOINT (https) a receiver of its own, such as a local node, else the server of the current
// account. What is collected is the server's level, never more.
val telemetryKey = buildEnv("MOQUI_ANDROID_TELEMETRY_KEY") ?: ""
require(Regex("^[A-Za-z0-9._~-]*$").matches(telemetryKey)) { "MOQUI_ANDROID_TELEMETRY_KEY: not an ingest key" }
val telemetryEndpoint = buildEnv("MOQUI_ANDROID_TELEMETRY_ENDPOINT") ?: ""
require(telemetryEndpoint.isEmpty() || Regex("^https://[A-Za-z0-9.:/_-]+$").matches(telemetryEndpoint)) {
    "MOQUI_ANDROID_TELEMETRY_ENDPOINT: not an https address"
}

// The web hosts whose links the app opens (crates/moqui-mobile/README.md "Links to the app"): MOQUI_ANDROID_LINK_HOSTS,
// host names apart by commas, none by default. With some, Android offers the app for an http or https link to one of
// them ("Open with"), and a shared text that holds one goes on as that link; the link goes to the server page
// (src/links.rs, which takes the same list at compile time). src/main's manifest names none: the build makes the
// manifest with the filter (linksManifest) and merges it. The share target for text is src/main's, in every build
// (src/share.rs).
val hostName = Regex("^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$")
val linkHosts = (buildEnv("MOQUI_ANDROID_LINK_HOSTS") ?: "").split(',').map { it.trim().lowercase() }
    .filter { it.isNotEmpty() }.distinct()
linkHosts.forEach { require(hostName.matches(it)) { "MOQUI_ANDROID_LINK_HOSTS: not a host name: $it" } }
// Optional custom URI schemes the app opens alongside MOQUI_ANDROID_LINK_HOSTS (comma-separated, none by default).
val schemeName = Regex("^[a-z][a-z0-9+.-]{1,31}$")
val reservedSchemes = setOf("http", "https", "file", "content", "javascript", "data", "intent", "about", "blob", "org.moqui.mobile")
val linkSchemes = (buildEnv("MOQUI_ANDROID_LINK_SCHEMES") ?: "").split(',').map { it.trim().lowercase() }
    .filter { it.isNotEmpty() }.distinct()
linkSchemes.forEach {
    require(schemeName.matches(it) && it !in reservedSchemes) { "MOQUI_ANDROID_LINK_SCHEMES: invalid scheme: $it" }
}
val linksManifest = layout.buildDirectory.file("generated/moqui-links/AndroidManifest.xml").get().asFile
if (linkHosts.isNotEmpty() || linkSchemes.isNotEmpty()) {
    linksManifest.parentFile.mkdirs()
    val hostFilter = if (linkHosts.isNotEmpty()) {
        val hosts = linkHosts.joinToString("\n") { "                <data android:host=\"$it\" />" }
        """            <intent-filter>
                <action android:name="android.intent.action.VIEW" />
                <category android:name="android.intent.category.DEFAULT" />
                <category android:name="android.intent.category.BROWSABLE" />
                <data android:scheme="https" />
                <data android:scheme="http" />
$hosts
            </intent-filter>"""
    } else ""
    val schemeFilter = if (linkSchemes.isNotEmpty()) {
        val schemes = linkSchemes.joinToString("\n") { "                <data android:scheme=\"$it\" />" }
        """            <intent-filter>
                <action android:name="android.intent.action.VIEW" />
                <category android:name="android.intent.category.DEFAULT" />
                <category android:name="android.intent.category.BROWSABLE" />
$schemes
            </intent-filter>"""
    } else ""
    val schemeQueries = if (linkSchemes.isNotEmpty()) {
        val q = linkSchemes.joinToString("\n") {
            """        <intent>
            <action android:name="android.intent.action.VIEW" />
            <category android:name="android.intent.category.BROWSABLE" />
            <data android:scheme="$it" />
        </intent>"""
        }
        "    <queries>\n$q\n    </queries>\n"
    } else ""
    linksManifest.writeText(
        """<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
$schemeQueries    <application>
        <activity android:name="org.moqui.mobile.MainActivity" android:exported="true">
$hostFilter
$schemeFilter
        </activity>
    </application>
</manifest>
"""
    )
}

android {
    val main = sourceSets.getByName("main")
    if (shellExtension == null) {
        main.java.srcDir("src/noExtension/java")
    } else {
        main.java.srcDir(shellExtension.resolve("java"))
        main.assets.srcDir(shellExtension.resolve("assets"))
        androidResources.noCompress.add("onnx")
        buildTypes.getByName("release").proguardFile(shellExtension.resolve("rules.pro"))
    }
    if (releaseKeystore != null) {
        signingConfigs {
            create("release") {
                storeFile = file(releaseKeystore)
                storePassword = System.getenv("MOQUI_ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("MOQUI_ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("MOQUI_ANDROID_KEY_PASSWORD")?.takeIf { it.isNotEmpty() }
                    ?: System.getenv("MOQUI_ANDROID_KEYSTORE_PASSWORD")
            }
        }
    }
    compileSdk = 37
    namespace = "org.moqui.mobile"
    defaultConfig {
        manifestPlaceholders["usesCleartextTraffic"] = "false"
        manifestPlaceholders["appLabel"] = appLabel ?: "@string/app_name"
        manifestPlaceholders["activityLabel"] = appLabel ?: "@string/main_activity_title"
        manifestPlaceholders["defaultAppId"] = defaultAppId
        applicationId = appId
        minSdk = 26
        targetSdk = 37
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "1").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.0")
        buildConfigField("boolean", "FCM", fcm.toString())
        buildConfigField("boolean", "CALLS", calls.toString())
        // the contacts sync's account type (ContactsSync.kt, res/xml/authenticator.xml and syncadapter.xml;
        // plans/archive/Comms-Messaging2.md §4): <applicationId>.account, so a second app built from this code keeps its own
        resValue("string", "account_type", "$appId.account")
        // the hosts and schemes of MOQUI_ANDROID_LINK_HOSTS / MOQUI_ANDROID_LINK_SCHEMES: a shared text's first matching link opens (MainActivity)
        buildConfigField("String[]", "LINK_HOSTS", linkHosts.joinToString(", ", "{", "}") { "\"$it\"" })
        buildConfigField("String[]", "LINK_SCHEMES", linkSchemes.joinToString(", ", "{", "}") { "\"$it\"" })
        buildConfigField("String", "TELEMETRY_KEY", "\"$telemetryKey\"")
        buildConfigField("String", "TELEMETRY_ENDPOINT", "\"$telemetryEndpoint\"")
        // the instrumented tests (src/androidTest: the chat notifications on a device; how to run them on the emulator:
        // docs/ui/Mobile-Client.md#tests)
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    if (fcm) {
        sourceSets.getByName("main").java.srcDir("src/fcm/java")
    }
    // a build type's resources take the place of main's of the same name
    if (appRes != null) {
        sourceSets.getByName("debug").res.srcDir(appRes)
        sourceSets.getByName("release").res.srcDir(appRes)
    }
    buildTypes {
        getByName("debug") {
            manifestPlaceholders["usesCleartextTraffic"] = "true"
            isDebuggable = true
            isJniDebuggable = true
            isMinifyEnabled = false
            packaging {
                jniLibs.keepDebugSymbols.add("*/arm64-v8a/*.so")
                jniLibs.keepDebugSymbols.add("*/armeabi-v7a/*.so")
                jniLibs.keepDebugSymbols.add("*/x86/*.so")
                jniLibs.keepDebugSymbols.add("*/x86_64/*.so")
            }
        }
        getByName("release") {
            if (releaseKeystore != null) {
                signingConfig = signingConfigs.getByName("release")
            }
            optimization {
               enable = true
            }
            proguardFiles(
                *fileTree(".") {
                  include("**/*.pro")
                  exclude("build/**")
                }.files.toTypedArray()
            )
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
    buildFeatures {
        buildConfig = true
        // the account type's resValue (defaultConfig): AGP 9 refuses a resValue unless this is on
        resValues = true
    }
}

// src/fcm's manifest (PushService) merged only with Firebase, and the links' only with link hosts.
androidComponents {
    onVariants { variant ->
        if (fcm) variant.sources.manifests.addStaticManifestFile("src/fcm/AndroidManifest.xml")
        if (linkHosts.isNotEmpty()) variant.sources.manifests.addStaticManifestFile(linksManifest.path)
        // a shell extension's own permissions, receivers and services (MOQUI_ANDROID_EXTENSION/AndroidManifest.xml)
        shellExtension?.resolve("AndroidManifest.xml")?.takeIf { it.exists() }?.let {
            variant.sources.manifests.addStaticManifestFile(it.path)
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

rust {
    rootDirRel = "../../../"
}

dependencies {
    shellExtension?.let { implementation(fileTree(it) { include("*.aar") }) }
    // rustls-platform-verifier's Kotlin component, at the version of the Rust crate in Cargo.lock (below).
    implementation("org.rustls:rustls-platform-verifier")
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    // the outbox sent in the background (FlushWorker.kt)
    implementation("androidx.work:work-runtime:2.10.1")
    // the ring's CallStyle notification and the full-screen intent check (CallService.kt)
    implementation("androidx.core:core:1.13.1")
    // UnifiedPush on a phone without Google Play (plans/archive/Comms-Messaging.md §7.4): a distributor's endpoint per account,
    // its pushes opened with the account's own push keys in Rust (RustKeyManager.kt)
    implementation("org.unifiedpush.android:connector:3.3.5")
    // the account's own mesh radio over USB (MeshRadio.kt, plans/archive/Chat-Mesh.md §4.7, CM10): USB serial drivers
    // on Android's USB host API (CDC-ACM, CP210x, CH340 and others), MIT, from JitPack (below)
    implementation("com.github.mik3y:usb-serial-for-android:3.12.0")
    // the vault as a Credential Manager provider of passwords and passkeys, Android 14 and later
    // (MoquiCredentialProviderService.kt, plans/archive/Autofill-Tools.md §3.12, §3.13): AndroidX, Apache-2.0, from Google's Maven
    implementation("androidx.credentials:credentials:1.6.0")
    // the shell's own telemetry (Measure.kt): opentelemetry-android (Apache-2.0) with its crash, ANR and slow rendering
    // instrumentations only (1.9.0 turns off the session and screen attributes), and the OTLP/HTTP exporter. agent-api
    // has the OpenTelemetryRum that core's builder makes, which core does not export
    implementation("io.opentelemetry.android:core:1.9.0-alpha")
    implementation("io.opentelemetry.android:agent-api:1.9.0")
    implementation("io.opentelemetry.android.instrumentation:crash:1.9.0-alpha")
    implementation("io.opentelemetry.android.instrumentation:anr:1.9.0-alpha")
    implementation("io.opentelemetry.android.instrumentation:slowrendering:1.9.0-alpha")
    implementation("io.opentelemetry:opentelemetry-exporter-otlp:1.68.0")
    if (fcm) {
        implementation(platform("com.google.firebase:firebase-bom:33.7.0"))
        implementation("com.google.firebase:firebase-messaging")
        // the installation deleted with the token at the last sign-out (FcmPush.stop, SEC-CLI-121)
        implementation("com.google.firebase:firebase-installations")
    }
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.4")
    androidTestImplementation("androidx.test:runner:1.5.2")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.5.0")
}

// rustls-platform-verifier's Android component (crates/moqui-client/README.md): its Maven archive on GitHub, at the
// version of rustls-platform-verifier-android in crates/moqui-mobile/Cargo.lock, as its README sets it up. The archive
// is pinned to a commit of its maven-archive branch (which has 0.1.0 to 0.2.0), not the branch itself, and serves only
// the org.rustls group; a newer rustls-platform-verifier-android needs the commit that added it here.
repositories {
    maven {
        url = uri(
            "https://github.com/rustls/rustls-platform-verifier/raw/" +
                "1aa691352a5e0c215210dfc9a3c2f2078639dc91/android-release-support/maven/"
        )
        content {
            includeGroup("org.rustls")
        }
    }
    // usb-serial-for-android is published on JitPack only; this repository serves only its group
    maven {
        url = uri("https://jitpack.io")
        content {
            includeModule("com.github.mik3y", "usb-serial-for-android")
        }
    }
}

abstract class RustlsVersion : ValueSource<String, RustlsVersion.Params> {
    interface Params : ValueSourceParameters {
        val lockFile: RegularFileProperty
    }

    companion object {
        const val CRATE_NAME = "rustls-platform-verifier-android"
    }

    override fun obtain(): String {
        val version = parameters.lockFile.get().asFile.readLines().let { lines ->
            val nameIdx = lines.indexOfFirst { it.trim() == "name = \"$CRATE_NAME\"" }
            if (nameIdx < 0) {
                null
            } else {
                lines.drop(nameIdx + 1)
                    .firstOrNull { it.trimStart().startsWith("version = ") }
                    ?.substringAfter('"', "")
                    ?.substringBefore('"', "")
                    ?.takeIf { it.isNotEmpty() }
            }
        }
        return version ?: error("$CRATE_NAME not found in Cargo.lock")
    }
}

val rustlsPlatformVerifierVersion = providers.of(RustlsVersion::class.java) {
    parameters.lockFile.set(layout.projectDirectory.file("../../../Cargo.lock"))
}

configurations.configureEach {
    resolutionStrategy.eachDependency {
        if (requested.group == "org.rustls" && requested.name == "rustls-platform-verifier") {
            useVersion(rustlsPlatformVerifierVersion.get())
            because("the Kotlin component must be the version of ${RustlsVersion.CRATE_NAME}")
        }
    }
}

apply(from = file("tauri.build.gradle.kts"))
