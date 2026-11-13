# Ouvre une fenêtre de réglages d'un jeu DANS l'émulateur, comme à la main : trouve le jeu dans la liste
# de l'émulateur, ouvre son menu clic droit et choisit l'entrée voulue.
# Tout passe par des messages envoyés aux fenêtres de l'émulateur : la souris ne bouge pas et rien n'est
# cliqué ailleurs, même si l'émulateur n'est pas au premier plan.
#
#   -Kind cemu : liste Windows de Cemu. Le jeu est retrouvé par son Title ID (title_list_cache.xml de Cemu),
#                sélectionné, puis le menu est demandé (Cemu le construit pour la ligne sélectionnée).
#   -Kind qt   : liste Qt (Yuzu et forks, Azahar/Citra). Le filtre de recherche, qui cherche aussi dans
#                le nom du fichier, ne laisse que ce jeu ; clic droit envoyé sur sa ligne.
#
# Écrit une ligne JSON : { ok, step, error? }. Ne modifie aucun fichier.
param(
  [Parameter(Mandatory)] [string]$Exe,
  [Parameter(Mandatory)] [ValidateSet('cemu', 'qt')] [string]$Kind,
  [Parameter(Mandatory)] [string]$Rom,
  [Parameter(Mandatory)] [string]$Menu,   # regex du libellé de l'entrée du menu clic droit
  [string]$CachePath = '',                # Cemu : title_list_cache.xml
  [int]$TimeoutSec = 45
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class W {
  public delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr p);
  [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr h, EnumProc cb, IntPtr p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr m);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetMenuString(IntPtr m, uint i, StringBuilder s, int n, uint f);
  [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint a, bool i, uint pid);
  [DllImport("kernel32.dll")] public static extern IntPtr VirtualAllocEx(IntPtr p, IntPtr a, UIntPtr s, uint t, uint pr);
  [DllImport("kernel32.dll")] public static extern bool VirtualFreeEx(IntPtr p, IntPtr a, UIntPtr s, uint t);
  [DllImport("kernel32.dll")] public static extern bool WriteProcessMemory(IntPtr p, IntPtr a, byte[] b, UIntPtr s, out UIntPtr w);
  [DllImport("kernel32.dll")] public static extern bool ReadProcessMemory(IntPtr p, IntPtr a, byte[] b, UIntPtr s, out UIntPtr r);
  [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }

  public static string ClassOf(IntPtr h) { var s = new StringBuilder(256); GetClassName(h, s, 256); return s.ToString(); }
  static uint PidOf(IntPtr h) { uint q; GetWindowThreadProcessId(h, out q); return q; }

  /** Première fenêtre visible du processus ayant cette classe. */
  public static IntPtr Top(uint pid, string cls) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, p) => { if (PidOf(h) == pid && IsWindowVisible(h) && ClassOf(h) == cls) { found = h; return false; } return true; }, IntPtr.Zero);
    return found;
  }
  /** Fenêtre du processus (classe `cls`) qui contient un contrôle de classe `childCls` ; renvoie ce contrôle. */
  public static IntPtr ChildOfAny(uint pid, string cls, string childCls, out IntPtr top) {
    IntPtr t = IntPtr.Zero, c = IntPtr.Zero;
    EnumWindows((h, p) => {
      if (PidOf(h) != pid || !IsWindowVisible(h) || ClassOf(h) != cls) return true;
      var k = Child(h, childCls); if (k == IntPtr.Zero) return true;
      t = h; c = k; return false; }, IntPtr.Zero);
    top = t; return c;
  }
  public static IntPtr Child(IntPtr parent, string cls) {
    IntPtr found = IntPtr.Zero;
    EnumChildWindows(parent, (h, p) => { if (ClassOf(h) == cls && IsWindowVisible(h)) { found = h; return false; } return true; }, IntPtr.Zero);
    return found;
  }
  /** Premier plan (Alt simulé : sinon Windows refuse à un processus d'arrière-plan). Sans effet sur la souris. */
  public static void Front(IntPtr h) {
    if (IsIconic(h)) ShowWindow(h, 9);
    keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero);
    SetForegroundWindow(h);
  }
  /** Clic droit envoyé par message à la fenêtre, en coordonnées écran (converties en coordonnées client). */
  public static void PostRightClick(IntPtr h, int sx, int sy) {
    var p = new POINT { X = sx, Y = sy }; ScreenToClient(h, ref p);
    var lp = (IntPtr)(((p.Y & 0xFFFF) << 16) | (p.X & 0xFFFF));
    PostMessage(h, 0x0204, (IntPtr)2, lp); PostMessage(h, 0x0205, IntPtr.Zero, lp);
  }

  // ---- Menu Win32 (#32768) ouvert par le processus ----
  public static IntPtr PopupMenu(uint pid) { return Top(pid, "#32768"); }
  public static string[] MenuItems(IntPtr menuWnd) {
    var hm = SendMessage(menuWnd, 0x01E1, IntPtr.Zero, IntPtr.Zero);   // MN_GETHMENU
    int n = GetMenuItemCount(hm); var r = new string[Math.Max(0, n)];
    for (int i = 0; i < n; i++) { var s = new StringBuilder(256); GetMenuString(hm, (uint)i, s, 256, 0x400); r[i] = s.ToString(); }
    return r;
  }
  /** Choisit l'entrée `index` : surlignée (MN_SELECTITEM) puis Entrée. */
  public static void ChooseMenuItem(IntPtr menuWnd, int index) {
    SendMessage(menuWnd, 0x01E5, (IntPtr)index, IntPtr.Zero);
    PostMessage(menuWnd, 0x0100, (IntPtr)0x0D, IntPtr.Zero);
    PostMessage(menuWnd, 0x0101, (IntPtr)0x0D, IntPtr.Zero);
  }

  // ---- Liste Windows (SysListView32) d'un autre processus : la mémoire des messages est allouée chez lui ----
  public static int Count(IntPtr lv) { return (int)SendMessage(lv, 0x1004, IntPtr.Zero, IntPtr.Zero); }      // LVM_GETITEMCOUNT
  public static int Columns(IntPtr lv) {
    var hd = SendMessage(lv, 0x101F, IntPtr.Zero, IntPtr.Zero);                                               // LVM_GETHEADER
    return hd == IntPtr.Zero ? 1 : (int)SendMessage(hd, 0x1200, IntPtr.Zero, IntPtr.Zero);                     // HDM_GETITEMCOUNT
  }
  static IntPtr Proc(IntPtr lv) { return OpenProcess(0x0008 | 0x0010 | 0x0020 | 0x0400, false, PidOf(lv)); }
  // LVITEMW (64 bits) : mask@0 iItem@4 iSubItem@8 state@12 stateMask@16 pszText@24 cchTextMax@32, 88 octets
  public static string Text(IntPtr lv, int item, int sub) {
    IntPtr p = Proc(lv); const int N = 520;
    IntPtr mem = VirtualAllocEx(p, IntPtr.Zero, (UIntPtr)(88 + N * 2), 0x3000, 0x04);
    try {
      var it = new byte[88]; UIntPtr n;
      BitConverter.GetBytes(sub).CopyTo(it, 8);
      BitConverter.GetBytes(mem.ToInt64() + 88).CopyTo(it, 24);
      BitConverter.GetBytes(N).CopyTo(it, 32);
      WriteProcessMemory(p, mem, it, (UIntPtr)88, out n);
      int len = (int)SendMessage(lv, 0x1073, (IntPtr)item, mem);                                                // LVM_GETITEMTEXTW
      var buf = new byte[N * 2]; ReadProcessMemory(p, (IntPtr)(mem.ToInt64() + 88), buf, (UIntPtr)(N * 2), out n);
      return Encoding.Unicode.GetString(buf, 0, Math.Max(0, Math.Min(len, N)) * 2);
    } finally { VirtualFreeEx(p, mem, UIntPtr.Zero, 0x8000); CloseHandle(p); }
  }
  /** Sélectionne uniquement la ligne `item` (sélection + focus) et la fait défiler à l'écran. */
  public static void Select(IntPtr lv, int item) {
    IntPtr p = Proc(lv);
    IntPtr mem = VirtualAllocEx(p, IntPtr.Zero, (UIntPtr)88, 0x3000, 0x04);
    try {
      var it = new byte[88]; UIntPtr n;
      BitConverter.GetBytes(3).CopyTo(it, 16);                       // stateMask ; state = 0 : tout désélectionner
      WriteProcessMemory(p, mem, it, (UIntPtr)88, out n);
      SendMessage(lv, 0x102B, (IntPtr)(-1), mem);                    // LVM_SETITEMSTATE
      BitConverter.GetBytes(3).CopyTo(it, 12);                       // state = LVIS_FOCUSED | LVIS_SELECTED
      WriteProcessMemory(p, mem, it, (UIntPtr)88, out n);
      SendMessage(lv, 0x102B, (IntPtr)item, mem);
      SendMessage(lv, 0x1013, (IntPtr)item, IntPtr.Zero);            // LVM_ENSUREVISIBLE
    } finally { VirtualFreeEx(p, mem, UIntPtr.Zero, 0x8000); CloseHandle(p); }
  }
}
'@

$A = [System.Windows.Automation.AutomationElement]
$CT = [System.Windows.Automation.ControlType]
$TS = [System.Windows.Automation.TreeScope]
$deadline = (Get-Date).AddSeconds($TimeoutSec)
$script:step = 'start'
function Done($ok, $err) { [Console]::Out.WriteLine((@{ ok = $ok; step = $script:step; error = $err } | ConvertTo-Json -Compress)); exit 0 }
function Wait($what, [scriptblock]$probe) {
  while ((Get-Date) -lt $deadline) { $r = & $probe; if ($r) { return $r }; Start-Sleep -Milliseconds 300 }
  Done $false $what
}
function Norm($s) { ($s -replace '\\', '/').TrimEnd('/').ToLowerInvariant() }

trap { Done $false $_.Exception.Message }

# ---- Processus de l'émulateur (le bon exécutable, pas une autre installation) ----
$script:step = 'process'
$proc = Wait "l'émulateur ne s'est pas lancé" {
  Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($Exe)) -ErrorAction SilentlyContinue |
    Where-Object { try { (Norm $_.Path) -eq (Norm $Exe) } catch { $false } } | Select-Object -First 1
}
$procId = [uint32]$proc.Id

if ($Kind -eq 'cemu') {
  # Title ID du jeu d'après le cache de Cemu (rempli quand Cemu parcourt ses dossiers de jeux)
  $script:step = 'cache'
  $romN = Norm $Rom
  $title = Wait "Cemu n'a pas trouvé ce jeu dans ses dossiers" {
    if (-not (Test-Path -LiteralPath $CachePath)) { return $null }
    try { [xml]$x = Get-Content -LiteralPath $CachePath -Raw -Encoding UTF8 } catch { return $null }
    $x.title_list.title | Where-Object { $p = Norm $_.path; $romN -eq $p -or $romN.StartsWith("$p/") } | Select-Object -First 1
  }
  $tid = $title.titleId.ToLowerInvariant()

  $script:step = 'window'
  # Fenêtre principale = celle qui contient la liste des jeux (pas une fenêtre de profil ou de packs déjà ouverte)
  $script:main = [IntPtr]::Zero
  $lv = Wait 'liste des jeux de Cemu introuvable' {
    $t = [IntPtr]::Zero; $h = [W]::ChildOfAny($procId, 'wxWindowNR', 'SysListView32', [ref]$t)
    if ($h -ne [IntPtr]::Zero) { $script:main = $t; $h }
  }
  $main = $script:main

  # Ligne du jeu : une de ses colonnes contient le Title ID (avec ou sans tiret)
  $script:step = 'list'
  $row = Wait 'jeu introuvable dans la liste de Cemu' {
    $cols = [W]::Columns($lv)
    for ($i = 0; $i -lt [W]::Count($lv); $i++) {
      for ($c = 0; $c -lt $cols; $c++) {
        if ((([W]::Text($lv, $i, $c) -replace '[^0-9A-Fa-f]', '').ToLowerInvariant()) -eq $tid) { return @{ i = $i } }
      }
    }
  }

  # Menu « clavier » (Cemu le construit pour la ligne sélectionnée), puis l'entrée voulue
  $script:step = 'menu'
  [W]::Select($lv, $row.i)
  [W]::Front($main)
  Start-Sleep -Milliseconds 200
  # WM_CONTEXTMENU, redemandé toutes les ~1,5 s : juste après une autre fenêtre, Cemu peut l'ignorer
  $script:tries = 0
  $menuWnd = Wait 'le menu clic droit ne s''est pas ouvert' {
    if ($script:tries++ % 5 -eq 0) { [W]::Select($lv, $row.i); [void][W]::PostMessage($lv, 0x007B, $lv, [IntPtr](-1)) }
    $h = [W]::PopupMenu($procId); if ($h -ne [IntPtr]::Zero) { $h }
  }
  $items = Wait 'menu vide' { $r = [W]::MenuItems($menuWnd); if ($r.Count) { , $r } }
  $index = -1
  for ($i = 0; $i -lt $items.Count; $i++) { if (($items[$i] -replace '&', '') -match $Menu) { $index = $i; break } }
  if ($index -lt 0) {
    [void][W]::PostMessage($menuWnd, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero)   # Échap : on referme
    Done $false ("entrée introuvable dans le menu : " + (($items | Where-Object { $_ }) -replace '&', '' -join ', '))
  }
  $script:step = 'invoke'
  [W]::ChooseMenuItem($menuWnd, $index)
  Done $true $null
}

# ---- Qt ----
$script:step = 'window'
$pidCond = New-Object System.Windows.Automation.PropertyCondition($A::ProcessIdProperty, [int]$procId)
$main = Wait "fenêtre de l'émulateur introuvable" {
  $A::RootElement.FindAll($TS::Children, $pidCond) | Where-Object { $_.Current.ClassName -match 'MainWindow' } | Select-Object -First 1
}
$hwnd = [IntPtr]$main.Current.NativeWindowHandle
$script:step = 'search'
$field = Wait 'champ de recherche de la liste introuvable' {
  $main.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.PropertyCondition($A::ClassNameProperty, 'GameListSearchField')))
}
$edit = $field.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $CT::Edit)))
$filter = $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
$tree = $main.FindFirst($TS::Descendants, (New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $CT::Tree)))
$grid = $tree.GetCurrentPattern([System.Windows.Automation.GridPattern]::Pattern)
$fileName = [IO.Path]::GetFileName($Rom).ToLowerInvariant()

# Le filtre ne doit laisser qu'un jeu. Une ligne de jeu a un « type de fichier » (4e colonne), pas une ligne de dossier.
$script:step = 'list'
$cell = Wait "jeu introuvable dans la liste de l'émulateur" {
  $filter.SetValue($fileName)
  Start-Sleep -Milliseconds 400
  $games = @()
  foreach ($c in $tree.FindAll($TS::Children, [System.Windows.Automation.Condition]::TrueCondition)) {
    $gi = $null
    if (-not $c.TryGetCurrentPattern([System.Windows.Automation.GridItemPattern]::Pattern, [ref]$gi)) { continue }
    if ($gi.Current.Column -ne 3 -or -not $c.Current.Name -or $c.Current.IsOffscreen) { continue }
    $games += $grid.GetItem($gi.Current.Row, 0)
  }
  if ($games.Count -eq 1) { return $games[0] }
}

$script:step = 'menu'
[W]::Front($hwnd)
Start-Sleep -Milliseconds 200
$b = $cell.Current.BoundingRectangle
$itemCond = New-Object System.Windows.Automation.PropertyCondition($A::ControlTypeProperty, $CT::MenuItem)
$names = @()
$script:tries = 0
$item = Wait 'le menu clic droit ne s''est pas ouvert' {
  if ($script:tries++ % 5 -eq 0) { [W]::PostRightClick($hwnd, [int]($b.Left + [Math]::Min(80, $b.Width / 2)), [int]($b.Top + $b.Height / 2)) }
  foreach ($w in $A::RootElement.FindAll($TS::Children, $pidCond)) {
    if ($w.Current.ClassName -ne 'QMenu') { continue }
    $all = $w.FindAll($TS::Descendants, $itemCond)
    $script:names = @($all | ForEach-Object { $_.Current.Name })
    foreach ($mi in $all) { if (($mi.Current.Name -replace '&', '') -match $Menu) { return $mi } }
    if ($all.Count) { [void][W]::PostMessage([IntPtr]$w.Current.NativeWindowHandle, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero); Done $false ("entrée introuvable dans le menu : " + ($script:names -join ', ')) }
  }
}
# Clic gauche envoyé sur l'entrée (et non « Invoke » d'accessibilité, qui attendrait la fermeture d'une fenêtre modale)
$script:step = 'invoke'
$menuHwnd = [IntPtr]$item.Current.NativeWindowHandle
if ($menuHwnd -eq [IntPtr]::Zero) { $menuHwnd = [IntPtr]([System.Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($item).Current.NativeWindowHandle) }
$b = $item.Current.BoundingRectangle
$p = New-Object W+POINT; $p.X = [int]($b.Left + $b.Width / 2); $p.Y = [int]($b.Top + $b.Height / 2)
[void][W]::ScreenToClient($menuHwnd, [ref]$p)
$lp = [IntPtr](($p.Y -shl 16) -bor ($p.X -band 0xFFFF))
[void][W]::PostMessage($menuHwnd, 0x0200, [IntPtr]::Zero, $lp)   # survol (Qt surligne l'entrée)
[void][W]::PostMessage($menuHwnd, 0x0201, [IntPtr]1, $lp)
[void][W]::PostMessage($menuHwnd, 0x0202, [IntPtr]::Zero, $lp)
Start-Sleep -Milliseconds 500
try { $filter.SetValue('') } catch { }   # la liste redevient complète derrière la fenêtre ouverte
Done $true $null
