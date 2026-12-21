pub use crate::desktop::Desktop as WindowsBackend;

pub(super) fn command() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.creation_flags(0x08000000).args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        BRIDGE,
    ]);
    cmd
}

const BRIDGE: &str = r#"
$ErrorActionPreference='Stop'
[Console]::InputEncoding=[Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$r=ConvertFrom-Json -InputObject ([Console]::In.ReadToEnd())
function Emit($value) {
    [Console]::Write((ConvertTo-Json -Compress -Depth 10 -InputObject $value))
    exit 0
}
Add-Type -AssemblyName System.Windows.Forms,System.Drawing,UIAutomationClient,UIAutomationTypes
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Collections.Generic;
using System.Text;
public static class Native {
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int left, top, right, bottom; }
    [StructLayout(LayoutKind.Sequential)]
    struct Input { public uint type; public Data data; }
    [StructLayout(LayoutKind.Explicit)]
    struct Data {
        [FieldOffset(0)] public Mouse mouse;
        [FieldOffset(0)] public Key key;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Mouse { public int x, y, data; public uint flags, time; public UIntPtr info; }
    [StructLayout(LayoutKind.Sequential)]
    struct Key { public ushort vk, scan; public uint flags, time; public UIntPtr info; }
    delegate bool Callback(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback callback, IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out Rect rect);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder b, int n);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint id);
    [DllImport("user32.dll")] static extern uint SendInput(uint n, Input[] input, int size);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    public static IntPtr[] Windows() {
        var handles=new List<IntPtr>();
        if (!EnumWindows(delegate(IntPtr h, IntPtr unused) {
            if (IsWindowVisible(h) && !IsIconic(h)) handles.Add(h);
            return true;
        },IntPtr.Zero)) throw new InvalidOperationException();
        return handles.ToArray();
    }
    public static string Title(IntPtr h) {
        var b=new StringBuilder(4096);
        GetWindowText(h,b,b.Capacity);
        return b.ToString();
    }
    public static uint Owner(IntPtr h) {
        uint id;
        GetWindowThreadProcessId(h,out id);
        return id;
    }
    static void Send(Input input) {
        if (SendInput(1,new Input[]{input},Marshal.SizeOf(typeof(Input)))!=1) throw new InvalidOperationException();
    }
    public static void Keyboard(ushort code,bool down,bool unicode) {
        var i=new Input();
        i.type=1;
        if (unicode) i.data.key.scan=code; else i.data.key.vk=code;
        i.data.key.flags=(unicode?4u:0u)|(down?0u:2u);
        Send(i);
    }
    public static void Pointer(uint flags,int data) {
        var i=new Input();
        i.data.mouse.flags=flags;
        i.data.mouse.data=data;
        Send(i);
    }
    public static void Move(int x,int y) {
        var i=new Input();
        i.data.mouse.flags=0xC001;
        i.data.mouse.x=(int)(((long)x-GetSystemMetrics(76))*65536/GetSystemMetrics(78));
        i.data.mouse.y=(int)(((long)y-GetSystemMetrics(77))*65536/GetSystemMetrics(79));
        Send(i);
    }
}
'@
[void][Native]::SetProcessDPIAware()
if ($r.op -eq 'permissions') {
    $active=[Environment]::UserInteractive -and [Native]::GetForegroundWindow() -ne [IntPtr]::Zero
    $uia=$null -ne [Windows.Automation.AutomationElement]::RootElement
    Emit @{accessibility=$uia;screen_recording=$active;input_monitoring=$false;tier0_ax_ready=$uia;note='UI Automation and interactive desktop availability. Elevated windows may reject input.'}
}
if ($r.op -eq 'displays') {
    $list=@()
    foreach ($screen in [Windows.Forms.Screen]::AllScreens) {
        $b=$screen.Bounds
        $list+=@{id=$list.Count;width_px=$b.Width;height_px=$b.Height;width_pt=$b.Width;height_pt=$b.Height;origin_x=$b.X;origin_y=$b.Y;scale_factor=1}
    }
    Emit $list
}
if ($r.op -eq 'cursor') {
    $p=[Windows.Forms.Cursor]::Position
    Emit @{x=$p.X;y=$p.Y}
}
if ($r.op -eq 'windows') {
    $list=@()
    $front=[Native]::Owner([Native]::GetForegroundWindow())
    foreach ($h in [Native]::Windows()) {
        $owner=[Native]::Owner($h)
        $b=New-Object Native+Rect
        if (![Native]::GetWindowRect($h,[ref]$b) -or $b.right -le $b.left -or $b.bottom -le $b.top) { continue }
        $name=(Get-Process -Id $owner -ErrorAction SilentlyContinue).ProcessName
        $box=@{x=$b.left;y=$b.top;w=$b.right-$b.left;h=$b.bottom-$b.top}
        $list+=@{pid=$owner;owner_name=[string]$name;title=[Native]::Title($h);bounds=$box;layer=0;is_target=($owner -eq $front);is_own=$false}
    }
    Emit $list
}
if ($r.op -eq 'screen') {
    $d=$r.display
    $format=[Drawing.Imaging.PixelFormat]::Format32bppArgb
    $bmp=[Drawing.Bitmap]::new($d.width_px,$d.height_px,$format)
    $g=[Drawing.Graphics]::FromImage($bmp)
    try { $g.CopyFromScreen($d.origin_x,$d.origin_y,0,0,$bmp.Size) } finally { $g.Dispose() }
    $rect=[Drawing.Rectangle]::new(0,0,$bmp.Width,$bmp.Height)
    $bits=$bmp.LockBits($rect,[Drawing.Imaging.ImageLockMode]::ReadOnly,$format)
    try {
        $bytes=New-Object byte[] ($bits.Stride*$bmp.Height)
        [Runtime.InteropServices.Marshal]::Copy($bits.Scan0,$bytes,0,$bytes.Length)
        [Console]::OpenStandardOutput().Write($bytes,0,$bytes.Length)
    } finally { $bmp.UnlockBits($bits); $bmp.Dispose() }
    exit 0
}
$a=$r.action
if ($r.op -eq 'tree' -or $r.mode -eq 'background') {
    $root=$null
    foreach ($h in [Native]::Windows()) {
        if ([Native]::Owner($h) -eq $r.pid -and [Native]::Title($h) -ceq $r.title) {
            $root=[Windows.Automation.AutomationElement]::FromHandle($h)
            break
        }
    }
    if (!$root) { throw 'Window unavailable' }
    $roles=@{Window='window';Button='button';Edit='text_field';Document='text_area';Hyperlink='link';MenuItem='menu_item';TabItem='tab';CheckBox='check_box';RadioButton='radio_button';ComboBox='combo_box';List='list';ListItem='list_item';Text='static_text';Image='image';Group='group';Pane='group';ToolBar='toolbar'}
    $queue=[Collections.Generic.Queue[object]]::new()
    $queue.Enqueue($root)
    $walker=[Windows.Automation.TreeWalker]::ControlViewWalker
    $nodes=[Collections.Generic.List[object]]::new()
    while ($queue.Count -gt 0 -and $nodes.Count -lt $r.limit) {
        $el=$queue.Dequeue()
        $info=$el.Current
        $secure=$info.IsPassword
        $role=$roles[$info.ControlType.ProgrammaticName.Split('.')[-1]]
        if (!$role) { $role='unknown' }
        $b=$info.BoundingRectangle
        $box=@{x=0;y=0;w=0;h=0}
        if (!$b.IsEmpty) { $box=@{x=[int]$b.X;y=[int]$b.Y;w=[int]$b.Width;h=[int]$b.Height} }
        $value=$null
        $pattern=$null
        if (!$secure -and $el.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern,[ref]$pattern)) {
            $value=$pattern.Current.Value
        }
        $actions=@($el.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName })
        $count=0
        if (!$secure -and $queue.Count+$nodes.Count+1 -lt $r.limit) {
            $child=$walker.GetFirstChild($el)
            while ($child -and $queue.Count+$nodes.Count+1 -lt $r.limit) {
                $queue.Enqueue($child)
                $count++
                $child=$walker.GetNextSibling($child)
            }
        }
        $node=@{ref_id=('@e'+($nodes.Count+1));role=$role;name=[string]$info.Name;value=$value;bounds=$box;enabled=$info.IsEnabled;focused=$info.HasKeyboardFocus;secure=$secure;actions=$actions;children_count=$count}
        $nodes.Add($node)
    }
    if ($r.op -eq 'tree') { Emit $nodes.ToArray() }
    $expected=$r.node
    if (!$node.enabled -or $node.ref_id -ne $expected.ref_id -or $node.role -ne $expected.role -or $node.name -cne $expected.name -or $node.secure -ne $expected.secure) { throw 'Stale reference' }
    foreach ($key in 'x','y','w','h') {
        if ($box[$key] -ne $expected.bounds.$key) { throw 'Stale bounds' }
    }
    switch ($a.op) {
        'click_ref' {
            if ($a.button -ne 'left' -or $a.count -ne 1) { throw 'Unsupported semantic click' }
            $el.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        }
        'focus_ref' { $el.SetFocus() }
        'type_ref' { $el.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($a.text) }
        default { throw 'Unsupported semantic input' }
    }
    Emit 'UIA'
}
function KeyCode([string]$name) {
    $aliases=@{ctrl='ControlKey';control='ControlKey';alt='Menu';shift='ShiftKey';meta='LWin';super='LWin';esc='Escape';backspace='Back'}
    if ($aliases.ContainsKey($name)) { $name=$aliases[$name] }
    if ($name -match '^[0-9]$') { $name='D'+$name }
    if ($name -notmatch '^[a-z][a-z0-9]*$') { throw 'Invalid key' }
    return [uint16][Enum]::Parse([Windows.Forms.Keys],$name,$true)
}
$buttons=@{left=2;right=8;middle=32}
$down=2
if ($a.button) { $down=$buttons[$a.button] }
if ($a.op -eq 'drag') {
    [Native]::Move($a.x1,$a.y1)
    [Native]::Pointer(2,0)
    try { [Native]::Move($a.x2,$a.y2) } finally { [Native]::Pointer(4,0) }
} elseif ($r.point -and $a.op -ne 'hold_mouse') {
    [Native]::Move($r.point.x,$r.point.y)
}
if ($a.op -in 'click','click_ref','double_click','focus_ref','type_ref') {
    $n=1
    if ($a.op -eq 'double_click') { $n=2 } elseif ($a.op -in 'click','click_ref') { $n=$a.count }
    for ($i=0;$i -lt $n;$i++) { [Native]::Pointer($down,0); [Native]::Pointer(2*$down,0) }
}
switch ($a.op) {
    'hold_mouse' { [Native]::Pointer($down,0) }
    'release_mouse' { [Native]::Pointer(2*$down,0) }
    'scroll' {
        if ($a.dy) { [Native]::Pointer(2048,120*$a.dy) }
        if ($a.dx) { [Native]::Pointer(4096,120*$a.dx) }
    }
    'hold' { [Native]::Keyboard((KeyCode $a.key),$true,$false) }
    'release' { [Native]::Keyboard((KeyCode $a.key),$false,$false) }
    'press' {
        $codes=@($a.keys | ForEach-Object { KeyCode $_ })
        $i=0
        try {
            while ($i -lt $codes.Length) { [Native]::Keyboard($codes[$i],$true,$false); $i++ }
        } finally {
            while ($i -gt 0) { $i--; [Native]::Keyboard($codes[$i],$false,$false) }
        }
    }
}
if ($a.op -in 'type','type_ref') {
    foreach ($ch in $a.text.ToCharArray()) {
        [Native]::Keyboard([uint16]$ch,$true,$true)
        [Native]::Keyboard([uint16]$ch,$false,$true)
    }
}
Emit 'SendInput'
"#;
