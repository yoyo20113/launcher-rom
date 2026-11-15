package com.launcherrom.mobile;

import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ContentResolver;
import android.content.Intent;
import android.content.UriPermission;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.net.Uri;
import android.provider.DocumentsContract;
import android.util.Base64;

import androidx.activity.result.ActivityResult;

import com.getcapacitor.JSArray;
import com.getcapacitor.JSObject;
import com.getcapacitor.Plugin;
import com.getcapacitor.PluginCall;
import com.getcapacitor.PluginMethod;
import com.getcapacitor.annotation.ActivityCallback;
import com.getcapacitor.annotation.CapacitorPlugin;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;

/**
 * Pont entre l'interface (www/) et Android :
 *  - dossiers de ROMs choisis par l'utilisateur (Storage Access Framework, permission gardée entre deux lancements)
 *  - scan récursif de ces dossiers
 *  - miniatures des jaquettes posées à côté des ROMs
 *  - émulateurs installés, lancement d'un jeu par Intent (avec droit de lecture sur la ROM)
 */
@CapacitorPlugin(name = "Launcher")
public class LauncherPlugin extends Plugin {

    private static final int MAX_FILES = 60000;
    private static final String[] COLUMNS = {
        DocumentsContract.Document.COLUMN_DOCUMENT_ID,
        DocumentsContract.Document.COLUMN_DISPLAY_NAME,
        DocumentsContract.Document.COLUMN_MIME_TYPE,
        DocumentsContract.Document.COLUMN_SIZE,
        DocumentsContract.Document.COLUMN_LAST_MODIFIED,
    };

    // ---------- Dossiers ----------

    @PluginMethod
    public void pickFolder(PluginCall call) {
        Intent intent = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION
            | Intent.FLAG_GRANT_WRITE_URI_PERMISSION
            | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
            | Intent.FLAG_GRANT_PREFIX_URI_PERMISSION);
        startActivityForResult(call, intent, "folderPicked");
    }

    @ActivityCallback
    private void folderPicked(PluginCall call, ActivityResult result) {
        if (call == null) return;
        Intent data = result.getData();
        Uri uri = data == null ? null : data.getData();
        if (uri == null) {
            call.resolve(new JSObject().put("cancelled", true));
            return;
        }
        ContentResolver cr = getContext().getContentResolver();
        try {
            cr.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        } catch (SecurityException e) {
            try {
                cr.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION);
            } catch (SecurityException e2) {
                call.reject("Android n'a pas donné l'accès à ce dossier.", "NO_PERMISSION");
                return;
            }
        }
        JSObject out = new JSObject();
        out.put("uri", uri.toString());
        out.put("name", treeName(uri));
        call.resolve(out);
    }

    /** Dossiers dont l'app a gardé l'accès. */
    @PluginMethod
    public void folders(PluginCall call) {
        JSArray list = new JSArray();
        for (UriPermission p : getContext().getContentResolver().getPersistedUriPermissions()) {
            if (!p.isReadPermission()) continue;
            JSObject o = new JSObject();
            o.put("uri", p.getUri().toString());
            o.put("name", treeName(p.getUri()));
            o.put("write", p.isWritePermission());
            list.put(o);
        }
        call.resolve(new JSObject().put("folders", list));
    }

    @PluginMethod
    public void releaseFolder(PluginCall call) {
        String s = call.getString("uri");
        if (s == null) { call.reject("uri manquant"); return; }
        Uri uri = Uri.parse(s);
        ContentResolver cr = getContext().getContentResolver();
        for (UriPermission p : cr.getPersistedUriPermissions()) {
            if (!p.getUri().equals(uri)) continue;
            int flags = (p.isReadPermission() ? Intent.FLAG_GRANT_READ_URI_PERMISSION : 0)
                | (p.isWritePermission() ? Intent.FLAG_GRANT_WRITE_URI_PERMISSION : 0);
            try { cr.releasePersistableUriPermission(uri, flags); } catch (SecurityException ignored) { }
        }
        call.resolve();
    }

    private String treeName(Uri tree) {
        try {
            String docId = DocumentsContract.getTreeDocumentId(tree);
            Uri doc = DocumentsContract.buildDocumentUriUsingTree(tree, docId);
            try (Cursor c = getContext().getContentResolver().query(doc,
                new String[] { DocumentsContract.Document.COLUMN_DISPLAY_NAME }, null, null, null)) {
                if (c != null && c.moveToFirst() && c.getString(0) != null) return c.getString(0);
            }
            int i = docId.lastIndexOf('/');
            return i >= 0 ? docId.substring(i + 1) : docId;
        } catch (Exception e) {
            return tree.getLastPathSegment();
        }
    }

    // ---------- Scan ----------

    /**
     * Liste récursive des fichiers d'un dossier choisi.
     * Chaque fichier : { uri, id (document id, ex « primary:ROMs/SNES/jeu.sfc »), name, size, modified, dirs[] }
     * dirs = dossiers traversés depuis le dossier choisi (lui compris), pour deviner la console.
     */
    @PluginMethod
    public void scan(PluginCall call) {
        String s = call.getString("uri");
        int maxDepth = call.getInt("maxDepth", 6);
        if (s == null) { call.reject("uri manquant"); return; }
        new Thread(() -> {
            try {
                Uri tree = Uri.parse(s);
                String rootId = DocumentsContract.getTreeDocumentId(tree);
                JSArray files = new JSArray();
                List<String> dirs = new ArrayList<>();
                dirs.add(treeName(tree));
                int[] count = { 0 };
                walk(tree, rootId, dirs, 0, maxDepth, files, count);
                JSObject out = new JSObject();
                out.put("files", files);
                out.put("truncated", count[0] >= MAX_FILES);
                call.resolve(out);
            } catch (SecurityException e) {
                call.reject("L'accès à ce dossier a été perdu : ajoute-le à nouveau.", "NO_PERMISSION");
            } catch (Exception e) {
                call.reject("Scan impossible : " + e.getMessage(), "SCAN_FAILED");
            }
        }).start();
    }

    private void walk(Uri tree, String parentId, List<String> dirs, int depth, int maxDepth, JSArray out, int[] count) {
        Uri children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, parentId);
        List<String[]> subDirs = new ArrayList<>();
        try (Cursor c = getContext().getContentResolver().query(children, COLUMNS, null, null, null)) {
            if (c == null) return;
            while (c.moveToNext()) {
                if (count[0] >= MAX_FILES) return;
                String id = c.getString(0);
                String name = c.getString(1);
                String mime = c.getString(2);
                if (id == null || name == null || name.startsWith(".")) continue;
                if (DocumentsContract.Document.MIME_TYPE_DIR.equals(mime)) {
                    subDirs.add(new String[] { id, name });
                    continue;
                }
                JSObject f = new JSObject();
                f.put("uri", DocumentsContract.buildDocumentUriUsingTree(tree, id).toString());
                f.put("id", id);
                f.put("name", name);
                f.put("size", c.isNull(3) ? 0 : c.getLong(3));
                f.put("modified", c.isNull(4) ? 0 : c.getLong(4));
                f.put("dirs", new JSArray(dirs));
                out.put(f);
                count[0]++;
            }
        }
        if (depth >= maxDepth) return;
        for (String[] d : subDirs) {
            dirs.add(d[1]);
            walk(tree, d[0], dirs, depth + 1, maxDepth, out, count);
            dirs.remove(dirs.size() - 1);
        }
    }

    // ---------- Jaquettes locales ----------

    /** Image réduite (JPEG en data URL) d'une jaquette rangée à côté des ROMs. */
    @PluginMethod
    public void thumbnail(PluginCall call) {
        String s = call.getString("uri");
        int max = call.getInt("max", 360);
        if (s == null) { call.reject("uri manquant"); return; }
        new Thread(() -> {
            ContentResolver cr = getContext().getContentResolver();
            Uri uri = Uri.parse(s);
            try {
                BitmapFactory.Options bounds = new BitmapFactory.Options();
                bounds.inJustDecodeBounds = true;
                try (InputStream in = cr.openInputStream(uri)) { BitmapFactory.decodeStream(in, null, bounds); }
                int sample = 1;
                while (bounds.outWidth / (sample * 2) >= max && bounds.outHeight / (sample * 2) >= max) sample *= 2;
                BitmapFactory.Options opts = new BitmapFactory.Options();
                opts.inSampleSize = sample;
                Bitmap bmp;
                try (InputStream in = cr.openInputStream(uri)) { bmp = BitmapFactory.decodeStream(in, null, opts); }
                if (bmp == null) { call.reject("Image illisible", "BAD_IMAGE"); return; }
                if (bmp.getWidth() > max) {
                    int h = Math.max(1, Math.round(bmp.getHeight() * (max / (float) bmp.getWidth())));
                    Bitmap scaled = Bitmap.createScaledBitmap(bmp, max, h, true);
                    if (scaled != bmp) bmp.recycle();
                    bmp = scaled;
                }
                ByteArrayOutputStream buf = new ByteArrayOutputStream();
                bmp.compress(Bitmap.CompressFormat.JPEG, 82, buf);
                bmp.recycle();
                String b64 = Base64.encodeToString(buf.toByteArray(), Base64.NO_WRAP);
                call.resolve(new JSObject().put("src", "data:image/jpeg;base64," + b64));
            } catch (Exception e) {
                call.reject("Image illisible : " + e.getMessage(), "BAD_IMAGE");
            }
        }).start();
    }

    // ---------- Émulateurs ----------

    /** Parmi les paquets donnés, ceux qui sont installés : { installed: [...] }. */
    @PluginMethod
    public void installed(PluginCall call) {
        JSArray pkgs = call.getArray("packages", new JSArray());
        PackageManager pm = getContext().getPackageManager();
        JSArray out = new JSArray();
        for (int i = 0; i < pkgs.length(); i++) {
            String p = pkgs.optString(i, null);
            if (p == null || p.isEmpty()) continue;
            try {
                pm.getPackageInfo(p, 0);
                out.put(p);
            } catch (PackageManager.NameNotFoundException ignored) { }
        }
        call.resolve(new JSObject().put("installed", out));
    }

    /**
     * Lance un jeu.
     *   component  « paquet/.Activite » ou « paquet/nom.complet.Activite » (facultatif)
     *   package    paquet seul (sans component : écran d'accueil de l'app, ou choix de l'activité par Android)
     *   action     android.intent.action.VIEW, MAIN… (VIEW par défaut)
     *   data, mime donnée de l'Intent (souvent l'URI content:// de la ROM)
     *   extras     { clé: texte }
     *   clearTask  repart d'une tâche propre (l'émulateur ne reprend pas le jeu d'avant)
     *   chooser    Android demande avec quelle app ouvrir
     * Les URI content:// présentes dans data ou extras reçoivent le droit de lecture (et d'écriture si on l'a).
     */
    @PluginMethod
    public void launch(PluginCall call) {
        String component = call.getString("component");
        String pkg = call.getString("package");
        String action = call.getString("action", Intent.ACTION_VIEW);
        String data = call.getString("data");
        String mime = call.getString("mime");
        JSObject extras = call.getObject("extras", new JSObject());
        boolean clearTask = call.getBoolean("clearTask", false);
        boolean chooser = call.getBoolean("chooser", false);

        Intent intent = new Intent(action);
        if (component != null && component.contains("/")) {
            String[] parts = component.split("/", 2);
            String cls = parts[1].startsWith(".") ? parts[0] + parts[1] : parts[1];
            intent.setClassName(parts[0], cls);
        } else if (pkg != null && !pkg.isEmpty()) {
            intent.setPackage(pkg);
        }
        if (data != null && !data.isEmpty()) {
            Uri d = Uri.parse(data);
            if (mime != null && !mime.isEmpty()) intent.setDataAndType(d, mime);
            else intent.setData(d);
        } else if (mime != null && !mime.isEmpty()) {
            intent.setType(mime);
        }

        List<Uri> grants = new ArrayList<>();
        if (data != null && data.startsWith("content://")) grants.add(Uri.parse(data));
        Iterator<String> keys = extras.keys();
        while (keys.hasNext()) {
            String k = keys.next();
            Object v = extras.opt(k);
            if (v == null) continue;
            String val = String.valueOf(v);
            intent.putExtra(k, val);
            if (val.startsWith("content://")) grants.add(Uri.parse(val));
        }
        if (!grants.isEmpty()) {
            ClipData clip = ClipData.newRawUri("rom", grants.get(0));
            for (int i = 1; i < grants.size(); i++) clip.addItem(new ClipData.Item(grants.get(i)));
            intent.setClipData(clip);
        }
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (clearTask) intent.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TASK | Intent.FLAG_ACTIVITY_CLEAR_TOP);

        boolean canWrite = !grants.isEmpty() && hasWrite(grants.get(0));
        int grant = Intent.FLAG_GRANT_READ_URI_PERMISSION | (canWrite ? Intent.FLAG_GRANT_WRITE_URI_PERMISSION : 0);
        intent.addFlags(grant);

        try {
            Intent toStart = chooser ? Intent.createChooser(intent, call.getString("title", "Ouvrir avec…")) : intent;
            if (chooser) toStart.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | grant);
            getActivity().startActivity(toStart);
            call.resolve();
        } catch (ActivityNotFoundException e) {
            call.reject("L'émulateur n'est pas installé, ou ne sait pas ouvrir ce jeu.", "APP_NOT_FOUND");
        } catch (SecurityException e) {
            call.reject("Android a refusé le lancement : " + e.getMessage(), "SECURITY");
        } catch (Exception e) {
            call.reject("Lancement impossible : " + e.getMessage(), "LAUNCH_FAILED");
        }
    }

    private boolean hasWrite(Uri doc) {
        // Une ROM « …/tree/<dossier>/document/<fichier> » dépend du dossier « …/tree/<dossier> » choisi
        String s = doc.toString();
        for (UriPermission p : getContext().getContentResolver().getPersistedUriPermissions()) {
            if (p.isWritePermission() && s.startsWith(p.getUri().toString() + "/document/")) return true;
        }
        return false;
    }

    /** Ouvre une app (pour la régler) : son écran d'accueil. */
    @PluginMethod
    public void openApp(PluginCall call) {
        String pkg = call.getString("package");
        Intent i = pkg == null ? null : getContext().getPackageManager().getLaunchIntentForPackage(pkg);
        if (i == null) { call.reject("App introuvable", "APP_NOT_FOUND"); return; }
        i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        getActivity().startActivity(i);
        call.resolve();
    }

    /** Ouvre un lien dans le navigateur ou le Play Store. */
    @PluginMethod
    public void openUrl(PluginCall call) {
        String url = call.getString("url");
        if (url == null) { call.reject("url manquante"); return; }
        try {
            Intent i = new Intent(Intent.ACTION_VIEW, Uri.parse(url));
            i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            getActivity().startActivity(i);
            call.resolve();
        } catch (ActivityNotFoundException e) {
            call.reject("Aucune app pour ouvrir ce lien", "APP_NOT_FOUND");
        }
    }
}
