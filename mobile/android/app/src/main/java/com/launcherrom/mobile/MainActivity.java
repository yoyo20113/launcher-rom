package com.launcherrom.mobile;

import android.os.Bundle;

import com.getcapacitor.BridgeActivity;

public class MainActivity extends BridgeActivity {
    @Override
    public void onCreate(Bundle savedInstanceState) {
        // Plugin local (dossiers de ROMs, scan, lancement des émulateurs) : à déclarer avant super.onCreate
        registerPlugin(LauncherPlugin.class);
        super.onCreate(savedInstanceState);
    }
}
