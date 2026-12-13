# The keep rules of the sim-sms library (plans/archive/Comms-Messaging2.md §2), merged into the app's release build only with
# the feature (consumerProguardFiles, build.gradle.kts). A class of org.moqui.simsms that Rust names by a string (the
# JNI calls of src/android.rs) or whose native methods it exports (Java_org_moqui_simsms_<Class>_<method>) is kept
# here, not in the app's proguard-rules.pro: crates/moqui-client/tests/android_settings.rs checks that each one is.

# Rust's calls (src/android.rs): SimSms.call(Context, String, String) and SimSms.bytes(Context, String, String, byte[])
-keep class org.moqui.simsms.SimSms { *; }
# Rust's exports (Java_org_moqui_simsms_SimSmsNative_*): the native methods, and the object they are on
-keep class org.moqui.simsms.SimSmsNative { *; }
# WorkManager makes the take's worker by its class name (the expedited and the 15-minute take)
-keep class org.moqui.simsms.SimTakeWorker { public <init>(android.content.Context, androidx.work.WorkerParameters); }
# and the Blocked list's 6-hour refresh
-keep class org.moqui.simsms.SimScreeningWorker { public <init>(android.content.Context, androidx.work.WorkerParameters); }
