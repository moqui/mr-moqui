// The sim-sms plugin's Android library (plans/archive/Comms-Messaging2.md §2): included in the app's Gradle project by
// moqui-mobile's tauri-build (gen/android/tauri.settings.gradle, app/tauri.build.gradle.kts) only in a build with the
// feature, so its manifest, permissions and classes are in the phone APK alone. Its package is org.moqui.simsms, outside
// the app's, and it names no class of the app's (a library cannot depend on :app): what passes between them goes
// through Rust. The SDK levels and the libraries are the app's (gen/android/app/build.gradle.kts).
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "org.moqui.simsms"
    compileSdk = 37

    defaultConfig {
        minSdk = 26
        consumerProguardFiles("consumer-rules.pro")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

dependencies {
    // the texts' notifications (MessagingStyle) and the take's expedited job (SimTakeWorker), at the app's versions
    implementation("androidx.core:core:1.13.1")
    implementation("androidx.work:work-runtime:2.10.1")
    implementation(project(":tauri-android"))
    testImplementation("junit:junit:4.13.2")
}
