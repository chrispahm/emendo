// Native UI Automation probe (IUIAutomation via COM), C# 5 for the .NET Framework compiler.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using UIAutomationClient;

public static class Probe {
    static CUIAutomation8Class U;
    static StringBuilder Out = new StringBuilder();
    static void W(string f, params object[] a) { Out.AppendLine(a.Length == 0 ? f : string.Format(f, a)); }

    static readonly Dictionary<int, string> Ct = new Dictionary<int, string> {
        {50004,"Edit"},{50030,"Document"},{50033,"Pane"},{50026,"Group"},{50025,"Custom"},{50032,"Window"},
        {50020,"Text"},{50000,"Button"},{50003,"ComboBox"},{50021,"ToolBar"},{50018,"Tab"},{50019,"TabItem"},
        {50005,"Hyperlink"},{50008,"List"},{50007,"ListItem"},{50031,"SplitButton"},{50037,"TitleBar"},{50011,"MenuItem"},{50010,"MenuBar"}
    };
    static readonly int[] PatIds = { 10002, 10014, 10024, 10032, 10018, 10004 };
    static readonly string[] PatNames = { "Value", "Text", "Text2", "TextEdit", "Legacy", "Scroll" };

    static string Short(string s, int n) { if (s == null) return ""; s = s.Replace("\r", "\\r").Replace("\n", "\\n"); return s.Length > n ? s.Substring(0, n) + "…" : s; }
    static string Hex(string s) { var b = new StringBuilder(); foreach (char c in s) b.AppendFormat("{0:X4} ", (int)c); return b.ToString().Trim(); }

    public static string Info(IUIAutomationElement e) {
        if (e == null) return "<null>";
        try {
            string ct; if (!Ct.TryGetValue(e.CurrentControlType, out ct)) ct = e.CurrentControlType.ToString();
            var r = e.CurrentBoundingRectangle;
            var pats = new List<string>();
            for (int i = 0; i < PatIds.Length; i++) if (e.GetCurrentPattern(PatIds[i]) != null) pats.Add(PatNames[i]);
            return string.Format("{0} class='{1}' fw='{2}' name='{3}' aid='{4}' pid={5} hwnd={6} pwd={7} focus={8} rect=({9},{10} {11}x{12}) [{13}]",
                ct, e.CurrentClassName, e.CurrentFrameworkId, Short(e.CurrentName, 40), Short(e.CurrentAutomationId, 30), e.CurrentProcessId,
                e.CurrentNativeWindowHandle, e.CurrentIsPassword, e.CurrentHasKeyboardFocus, r.left, r.top, r.right - r.left, r.bottom - r.top, string.Join(",", pats));
        } catch (Exception x) { return "<error " + x.Message + ">"; }
    }

    static string Rects(IUIAutomationTextRange r) {
        var a = r.GetBoundingRectangles() as double[];
        if (a == null || a.Length == 0) return "(none)";
        var parts = new List<string>();
        for (int k = 0; k + 3 < a.Length; k += 4) parts.Add(string.Format("({0:0},{1:0} {2:0}x{3:0})", a[k], a[k + 1], a[k + 2], a[k + 3]));
        return string.Join(" ", parts);
    }

    static IUIAutomationTextRange Doc;
    // Offset of an endpoint = number of UTF-16 units from the document start to it.
    static int OffsetOf(IUIAutomationTextRange range, TextPatternRangeEndpoint ep) {
        var r = Doc.Clone();
        r.MoveEndpointByRange(TextPatternRangeEndpoint.TextPatternRangeEndpoint_End, range, ep);
        return r.GetText(-1).Length;
    }
    // Robust: Character units are UTF-16 in RichEdit but code points in Chromium.
    // Move, measure the real UTF-16 offset, correct by the difference.
    static IUIAutomationTextRange RangeAtUtf16(int start, int len, out int steps) {
        var S = TextPatternRangeEndpoint.TextPatternRangeEndpoint_Start; var E = TextPatternRangeEndpoint.TextPatternRangeEndpoint_End;
        var r = Doc.Clone(); r.MoveEndpointByRange(E, r, S);
        r.Move(TextUnit.TextUnit_Character, start);
        steps = 1;
        for (int d = start - OffsetOf(r, S); d != 0 && steps < 6; d = start - OffsetOf(r, S), steps++) r.Move(TextUnit.TextUnit_Character, d);
        r.MoveEndpointByUnit(E, TextUnit.TextUnit_Character, len);
        for (int k = 0, d = start + len - OffsetOf(r, E); d != 0 && k < 6; k++, d = start + len - OffsetOf(r, E)) r.MoveEndpointByUnit(E, TextUnit.TextUnit_Character, d);
        return r;
    }
    static IUIAutomationTextRange RangeAt(int start, int len, out int moved) {
        var r = Doc.Clone();
        r.MoveEndpointByRange(TextPatternRangeEndpoint.TextPatternRangeEndpoint_End, r, TextPatternRangeEndpoint.TextPatternRangeEndpoint_Start);
        moved = r.Move(TextUnit.TextUnit_Character, start);
        r.MoveEndpointByUnit(TextPatternRangeEndpoint.TextPatternRangeEndpoint_End, TextUnit.TextUnit_Character, len);
        return r;
    }

    [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] struct UNION { [FieldOffset(0)] public KEYBDINPUT k; [FieldOffset(0)] public MOUSEINPUT m; }
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public UNION u; }
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    static uint TypeText(string s) {
        var list = new List<INPUT>();
        foreach (char c in s) foreach (uint up in new uint[] { 0, 2 }) {
            var i = new INPUT(); i.type = 1; i.u.k.wScan = c; i.u.k.dwFlags = 4 /*UNICODE*/ | up; list.Add(i);
        }
        return SendInput((uint)list.Count, list.ToArray(), Marshal.SizeOf(typeof(INPUT)));
    }

    static IUIAutomationElement FindTextElement(int pid, string expect) {
        var cond = U.CreateAndCondition(U.CreatePropertyCondition(30002, pid), U.CreatePropertyCondition(30040, true));
        var sw = Stopwatch.StartNew();
        var all = U.GetRootElement().FindAll(TreeScope.TreeScope_Descendants, cond);
        W("FindAll(pid={0}, IsTextPatternAvailable): {1} elements in {2} ms", pid, all.Length, sw.ElapsedMilliseconds);
        IUIAutomationElement found = null;
        for (int k = 0; k < all.Length; k++) {
            var c = all.GetElement(k);
            var tp = (IUIAutomationTextPattern)c.GetCurrentPattern(10014);
            string t = tp.DocumentRange.GetText(300);
            W("  cand: {0} text='{1}'", Info(c), Short(t, 30));
            bool ok = expect.StartsWith("aid=") ? c.CurrentAutomationId == expect.Substring(4) : (expect == "" || t.Contains(expect));
            if (found == null && ok) found = c;
        }
        return found;
    }

    public static string Run(int pid, string expect, string word, bool focus, bool select, bool replace, int treeDepth) {
        Out.Clear();
        U = new CUIAutomation8Class();
        IUIAutomationElement el = null;
        if (pid != 0) {
            el = FindTextElement(pid, expect);
            if (el != null && focus) { el.SetFocus(); Thread.Sleep(400); }
        }
        var focused = U.GetFocusedElement();
        W("FOCUSED: {0}", Info(focused));
        if (el == null) el = focused;
        W("ELEMENT: {0}", Info(el));
        W("same as focused: {0}", U.CompareElements(el, focused));
        var walker = U.ControlViewWalker;
        var p = walker.GetParentElement(el);
        for (int d = 0; p != null && d < 7; d++) { W("   ^ {0}", Info(p)); p = walker.GetParentElement(p); }

        var vpo = el.GetCurrentPattern(10002) as IUIAutomationValuePattern;
        if (vpo != null) W("ValuePattern: readOnly={0} valueLen={1}", vpo.CurrentIsReadOnly, (vpo.CurrentValue ?? "").Length);
        var lpo = el.GetCurrentPattern(10018) as IUIAutomationLegacyIAccessiblePattern;
        if (lpo != null) W("MSAA: role={0} state=0x{1:X}", lpo.CurrentRole, lpo.CurrentState);
        var tp = el.GetCurrentPattern(10014) as IUIAutomationTextPattern;
        if (tp == null) { W("no TextPattern"); }
        else TextTests(el, tp, word, select, replace);
        if (treeDepth > 0) { W("raw subtree:"); Dump(U.RawViewWalker, el, 0, treeDepth); }
        return Out.ToString();
    }

    static void Dump(IUIAutomationTreeWalker w, IUIAutomationElement n, int depth, int max) {
        W("{0}{1}", new string(' ', depth * 2), Info(n));
        if (depth >= max) return;
        var c = w.GetFirstChildElement(n);
        for (int k = 0; c != null && k < 12; k++) { Dump(w, c, depth + 1, max); c = w.GetNextSiblingElement(c); }
    }

    static void TextTests(IUIAutomationElement el, IUIAutomationTextPattern tp, string word, bool select, bool replace) {
        var S = TextPatternRangeEndpoint.TextPatternRangeEndpoint_Start;
        var E = TextPatternRangeEndpoint.TextPatternRangeEndpoint_End;
        Doc = tp.DocumentRange;
        var sw = Stopwatch.StartNew();
        string full = Doc.GetText(-1);
        W("TextPattern: len(utf16)={0} GetText(-1)={1} ms selectionSupport={2}", full.Length, sw.ElapsedMilliseconds, tp.SupportedTextSelection);
        W("text: {0}", Short(full, 400));
        var sel = tp.GetSelection();
        for (int k = 0; k < sel.Length; k++) {
            var s = sel.GetElement(k);
            W("selection[{0}]: [{1},{2}) '{3}' rects={4}", k, OffsetOf(s, S), OffsetOf(s, E), Short(s.GetText(40), 40), Rects(s));
        }
        var t2 = el.GetCurrentPattern(10024) as IUIAutomationTextPattern2;
        if (t2 != null) {
            int active; var caret = t2.GetCaretRange(out active);
            W("TextPattern2.GetCaretRange: active={0} offset={1} rects={2}", active, OffsetOf(caret, S), Rects(caret));
        }
        int i = full.IndexOf(word, StringComparison.Ordinal);
        if (i >= 0) {
            sw.Restart(); int moved; var r = RangeAt(i, word.Length, out moved); long ms = sw.ElapsedMilliseconds;
            string got = r.GetText(-1);
            W("Move(Character, utf16 {0}) moved {1} -> '{2}' match={3} ({4} ms)", i, moved, got, got == word, ms);
            W("  bounds: {0}", Rects(r));
            { int steps; var rr = RangeAtUtf16(i, word.Length, out steps); W("RangeAtUtf16 -> '{0}' match={1} ({2} correction steps)", rr.GetText(-1), rr.GetText(-1) == word, steps); r = rr; }
            sw.Restart(); int back = OffsetOf(r, S); W("  OffsetOf(range) = {0} ({1} ms)", back, sw.ElapsedMilliseconds);
            var f = Doc.FindText(word, 0, 0);
            if (f != null) W("FindText -> '{0}' at {1} bounds={2}", f.GetText(-1), OffsetOf(f, S), Rects(f));
            var lr = r.Clone(); lr.ExpandToEnclosingUnit(TextUnit.TextUnit_Line); W("  line unit: '{0}' bounds={1}", Short(lr.GetText(-1), 80), Rects(lr));
            var pr = r.Clone(); pr.ExpandToEnclosingUnit(TextUnit.TextUnit_Paragraph); W("  paragraph unit: '{0}' at {1}", Short(pr.GetText(-1), 80), OffsetOf(pr, S));
            if (select) {
                r.Select(); Thread.Sleep(250);
                var s2 = tp.GetSelection().GetElement(0);
                W("after Select(): selection='{0}' at {1}; element still focused={2}", s2.GetText(-1), OffsetOf(s2, S), U.CompareElements(U.GetFocusedElement(), el));
                if (replace) {
                    uint fgPid; GetWindowThreadProcessId(GetForegroundWindow(), out fgPid);
                    W("foreground pid before typing: {0} (element pid {1})", fgPid, el.CurrentProcessId);
                    if (fgPid != (uint)el.CurrentProcessId) { W("not typing: another app is in front"); return; }
                    W("SendInput sent {0} events", TypeText("Fehler"));
                    Thread.Sleep(500);
                    string after = Doc.GetText(-1);
                    W("after typing: has 'Fehler'={0}, 'Fehlre' gone={1}", after.Contains("Fehler"), !after.Contains("Fehlre"));
                }
            }
        } else W("word '{0}' not in text", word);
        int e = full.IndexOf(char.ConvertFromUtf32(0x1F600), StringComparison.Ordinal);
        if (e >= 0) {
            int moved; var r = RangeAt(e, 1, out moved); string t = r.GetText(-1);
            W("emoji at utf16 {0}: one Character unit = {1} utf16 units [{2}]", e, t.Length, Hex(t));
            r = RangeAt(e + 2, 4, out moved);
            W("  Move(utf16 index after emoji) -> '{0}' expected '{1}'", r.GetText(-1), full.Substring(e + 2, Math.Min(4, full.Length - e - 2)));
        }
        int nl = full.IndexOfAny(new[] { '\r', '\n' });
        if (nl >= 0) {
            W("line break units: [{0}]", Hex(full.Substring(nl, Math.Min(2, full.Length - nl))));
            int after = full[nl] == '\r' && nl + 1 < full.Length && full[nl + 1] == '\n' ? nl + 2 : nl + 1;
            int moved; var r = RangeAt(after, 6, out moved);
            W("  Move(utf16 index after break) -> '{0}' expected '{1}'", r.GetText(-1), full.Substring(after, Math.Min(6, full.Length - after)));
        }
        var vis = tp.GetVisibleRanges();
        for (int k = 0; k < vis.Length; k++) { var v = vis.GetElement(k); W("visible[{0}]: [{1},{2})", k, OffsetOf(v, S), OffsetOf(v, E)); }
        try {
            var b = el.CurrentBoundingRectangle;
            var pt = new tagPOINT { x = b.left + 30, y = b.top + 15 };
            var hit = tp.RangeFromPoint(pt); hit.ExpandToEnclosingUnit(TextUnit.TextUnit_Word);
            W("RangeFromPoint({0},{1}) -> word '{2}' at {3}", pt.x, pt.y, hit.GetText(30).Trim(), OffsetOf(hit, S));
        } catch (Exception x) { W("RangeFromPoint failed: {0}", x.Message); }
    }
}
