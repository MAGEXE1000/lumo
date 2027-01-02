# Keep ZXing core barcode classes intact
-keep class com.google.zxing.** { *; }
-dontwarn com.google.zxing.**

# Keep CameraX surface provider & metadata
-keep class androidx.camera.** { *; }

# Keep Android entry points referenced by Manifest / XML
-keep class com.lumo.drop.MainActivity
-keep class com.lumo.drop.ShareReceiverActivity
-keep class com.lumo.drop.ClipboardTileService
-keep class com.lumo.drop.ClipboardBeamActivity
-keep class com.lumo.drop.TransferForegroundService

# Strip verbose debug logs in release
-assumenosideeffects class android.util.Log {
    public static int d(...);
    public static int v(...);
}
