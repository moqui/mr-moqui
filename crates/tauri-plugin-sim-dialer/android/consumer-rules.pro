# The keep rules of the sim-dialer library (plans/archive/Comms-Messaging2.md §3), merged into the app's release build only
# with the feature (consumerProguardFiles, build.gradle.kts). A class of org.moqui.simdialer that Rust names by a string
# (the JNI calls of src/android.rs) or whose native methods it exports (Java_org_moqui_simdialer_<Class>_<method>) is
# kept here, not in the app's proguard-rules.pro: crates/moqui-client/tests/android_settings.rs checks that each one is.
# The role's state and request (src/android.rs role_state, role_request)
-keep class org.moqui.simdialer.SimRole { *; }
# The SIMs, placing a call, voicemail and the call log (src/android.rs sims, place, voicemail, call_log, mark_seen)
-keep class org.moqui.simdialer.SimCalls { *; }
# The Kotlin's calls into Rust (Java_org_moqui_simdialer_SimDialerNative_*)
-keep class org.moqui.simdialer.SimDialerNative { *; }
# The call screen for the shell's call bar (src/android.rs show_call_screen)
-keep class org.moqui.simdialer.SimCallActivity { *; }
