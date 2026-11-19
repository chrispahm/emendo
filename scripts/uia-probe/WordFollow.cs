// Do Word's UIA text ranges follow edits made before them? Keeps ranges of the caret's paragraph
// and its neighbours, types in the caret's paragraph, and reads the kept ranges again.
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using UIAutomationClient;

public static class WordFollow {
    static StringBuilder O = new StringBuilder();
    static void W(string f, params object[] a) { O.AppendLine(a.Length == 0 ? f : string.Format(f, a)); }
    const TextPatternRangeEndpoint S = TextPatternRangeEndpoint.TextPatternRangeEndpoint_Start, E = TextPatternRangeEndpoint.TextPatternRangeEndpoint_End;
    const TextUnit PARA = TextUnit.TextUnit_Paragraph;
    static string Esc(string s, int n) { if (s == null) return "<null>"; s = s.Replace("\r", "\\r").Replace("\a", "\\a"); return s.Length > n ? s.Substring(0, n) + "…" : s; }

    static IUIAutomationTextRange Doc;
    static int wordPid;
    static IUIAutomationTextRange[] kept;
    static string[] names = { "para -2", "caret para", "para +1", "para +5", "point at +5 start" };
    static int[] shift = { -2, 0, 1, 5 };

    public static string Run(long hwnd) {
        O.Clear();
        try { Inner(hwnd); } catch (Exception x) { W("!! {0}: {1}\n{2}", x.GetType().Name, x.Message, x.StackTrace); }
        return O.ToString();
    }

    // Paragraph `k` paragraphs away from the paragraph that contains `at`.
    static IUIAutomationTextRange Para(IUIAutomationTextRange at, int k) {
        var r = at.Clone(); r.MoveEndpointByRange(E, r, S); r.ExpandToEnclosingUnit(PARA);
        if (k != 0) { r.Move(PARA, k); r.ExpandToEnclosingUnit(PARA); }
        return r;
    }
    static int Between(IUIAutomationTextRange a, IUIAutomationTextRange b) {
        var r = a.Clone(); r.MoveEndpointByRange(E, b, S); return r.GetText(-1).Length;
    }

    static void Report(string state, IUIAutomationTextRange anchor) {
        W("-- {0}", state);
        for (int k = 0; k < kept.Length; k++) {
            var r = kept[k];
            string text = r.GetText(60);
            string line = string.Format("  {0,-18} kept: '{1}'", names[k], Esc(text, 50));
            if (k < shift.Length) {
                var fresh = Para(anchor, shift[k]);
                bool same = fresh.CompareEndpoints(S, r, S) == 0 && fresh.CompareEndpoints(E, r, E) == 0;
                line += string.Format("  same as a fresh paragraph range: {0}", same);
                if (!same) line += string.Format(" (fresh: '{0}')", Esc(fresh.GetText(60), 50));
            }
            W(line);
        }
        W("  units from the caret paragraph's start to para +5 (kept ranges): {0}", Between(kept[1], kept[3]));
        W("  units from para +5 to the kept point: {0}", Between(kept[3], kept[4]));
    }

    static void Inner(long hwnd) {
        var u = new CUIAutomation8Class();
        var el = u.ElementFromHandle(WordWindow.Document(hwnd));
        wordPid = el.CurrentProcessId;
        var tp = (IUIAutomationTextPattern)el.GetCurrentPattern(10014);
        Doc = tp.DocumentRange;
        var t2 = (IUIAutomationTextPattern2)el.GetCurrentPattern(10024);
        int active; var caret = t2.GetCaretRange(out active);

        var p = Para(caret, 0);
        var point = Para(caret, 5); point.MoveEndpointByRange(E, point, S);
        kept = new[] { Para(caret, -2), p, Para(caret, 1), Para(caret, 5), point };
        // Undo is checked on the text from para -2 to para +1 (kept ranges follow the edits).
        string original = Span();
        Report("before", p);

        // Caret to the start of its paragraph, then type there.
        // Word ignored keys sent right after it came to the front once; wait a little longer.
        var start = p.Clone(); start.MoveEndpointByRange(E, start, S); start.Select(); Thread.Sleep(800);
        if (!Front()) return;
        Keys(Unicode("Emendo ")); Thread.Sleep(500);
        Report("after typing 'Emendo ' at the start of the caret paragraph", Caret(t2));
        if (!Front()) return;
        Keys(Vk(0x0D)); Thread.Sleep(500);
        Report("after Enter (the caret paragraph is split)", Caret(t2));

        int undos = 0;
        while (undos < 4 && Span() != original) {
            if (!Front()) return;
            Keys(Ctrl(0x5A)); Thread.Sleep(500); undos++;
        }
        W("Ctrl+Z pressed {0} times; text from para -2 to para +1 as before: {1}", undos, Span() == original);
        Report("after undo", Caret(t2));
    }

    static string Span() { var r = kept[0].Clone(); r.MoveEndpointByRange(E, kept[2], E); return r.GetText(-1); }

    static IUIAutomationTextRange Caret(IUIAutomationTextPattern2 t2) { int a; return t2.GetCaretRange(out a); }

    [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] struct UNION { [FieldOffset(0)] public KEYBDINPUT k; [FieldOffset(0)] public MOUSEINPUT m; }
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public UNION u; }
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);

    static bool Front() {
        uint pid; GetWindowThreadProcessId(GetForegroundWindow(), out pid);
        if (pid == (uint)wordPid) return true;
        W("stopping: another app is in front (pid {0}, Word {1})", pid, wordPid); return false;
    }
    static INPUT Key(ushort vk, ushort scan, uint flags) { var i = new INPUT(); i.type = 1; i.u.k.wVk = vk; i.u.k.wScan = scan; i.u.k.dwFlags = flags; return i; }
    static List<INPUT> Unicode(string s) {
        var l = new List<INPUT>();
        foreach (char c in s) { l.Add(Key(0, c, 4)); l.Add(Key(0, c, 4 | 2)); }
        return l;
    }
    static List<INPUT> Vk(ushort vk) { return new List<INPUT> { Key(vk, 0, 0), Key(vk, 0, 2) }; }
    static List<INPUT> Ctrl(ushort vk) { return new List<INPUT> { Key(0x11, 0, 0), Key(vk, 0, 0), Key(vk, 0, 2), Key(0x11, 0, 2) }; }
    static void Keys(List<INPUT> l) {
        uint sent = SendInput((uint)l.Count, l.ToArray(), Marshal.SizeOf(typeof(INPUT)));
        if (sent != l.Count) W("  SendInput sent {0} of {1} events (error {2})", sent, l.Count, Marshal.GetLastWin32Error());
    }
}
