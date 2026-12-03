# The keep rules of the sim-dialer library (plans/Comms-Messaging2.md §3), merged into the app's release build only
# with the feature (consumerProguardFiles, build.gradle.kts). A class of org.moqui.simdialer that Rust names by a string
# (the JNI calls of src/android.rs) or whose native methods it exports (Java_org_moqui_simdialer_<Class>_<method>) is
# kept here, not in the app's proguard-rules.pro: crates/moqui-client/tests/android_settings.rs checks that each one is.
