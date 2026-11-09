// Is Word's GetText capped at 65,000 units, and how do we get offsets past it?
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Text;
using UIAutomationClient;

public static class LongDoc2 {
    static StringBuilder O = new StringBuilder();
    static void W(string f, params object[] a) { O.AppendLine(a.Length == 0 ? f : string.Format(f, a)); }
    const TextPatternRangeEndpoint S = TextPatternRangeEndpoint.TextPatternRangeEndpoint_Start, E = TextPatternRangeEndpoint.TextPatternRangeEndpoint_End;
    const TextUnit CH = TextUnit.TextUnit_Character, PARA = TextUnit.TextUnit_Paragraph;
    static string Esc(string s, int n) { if (s == null) return "<null>"; s = s.Replace("\r", "\\r").Replace("\a", "\\a"); return s.Length > n ? s.Substring(0, n) + "…" : s; }

    public static string Run(long hwnd) {
        O.Clear();
        try { Inner(hwnd); } catch (Exception x) { W("!! {0}: {1}\n{2}", x.GetType().Name, x.Message, x.StackTrace); }
        return O.ToString();
    }
    static void Inner(long hwnd) {
        var u = new CUIAutomation8Class();
        var el = u.ElementFromHandle(WordWindow.Document(hwnd));
        var tp = (IUIAutomationTextPattern)el.GetCurrentPattern(10014);
        var doc = tp.DocumentRange;
        var sw = Stopwatch.StartNew();
        foreach (int max in new[] { -1, 65000, 65001, 100000, 1000000 }) { sw.Restart(); int n = doc.GetText(max).Length; W("doc.GetText({0}) -> {1} units ({2} ms)", max, n, sw.ElapsedMilliseconds); }

        // Walk paragraphs without offsets: sum their lengths.
        sw.Restart();
        var p = doc.Clone(); p.MoveEndpointByRange(E, p, S);
        var starts = new List<int>(); var ranges = new List<IUIAutomationTextRange>(); int sum = 0;
        for (int k = 0; k < 20000; k++) {
            var q = p.Clone(); q.ExpandToEnclosingUnit(PARA);
            if (ranges.Count > 0 && q.CompareEndpoints(S, ranges[ranges.Count - 1], S) <= 0) break;
            string s = q.GetText(-1);
            starts.Add(sum); ranges.Add(q); sum += s.Length;
            if (p.Move(PARA, 1) == 0) break;
        }
        W("paragraph walk without offsets: {0} paragraphs, {1} units total, {2} ms ({3:0.0} ms per paragraph)", ranges.Count, sum, sw.ElapsedMilliseconds, (double)sw.ElapsedMilliseconds / Math.Max(1, ranges.Count));
        int longest = 0; for (int k = 0; k < ranges.Count; k++) longest = Math.Max(longest, (k + 1 < ranges.Count ? starts[k + 1] : sum) - starts[k]);
        W("longest paragraph: {0} units", longest);

        // Is the cap per call? Text from the paragraph after 60,000 to the end.
        int idx = starts.FindIndex(x => x >= 60000);
        if (idx >= 0) {
            var tail = doc.Clone(); tail.MoveEndpointByRange(S, ranges[idx], S);
            sw.Restart(); int n = tail.GetText(-1).Length;
            W("GetText(-1) from offset {0} to the end: {1} units (expected {2}) ({3} ms)", starts[idx], n, sum - starts[idx], sw.ElapsedMilliseconds);
            // Offset by text length past the cap: wrong?
            var pre = doc.Clone(); pre.MoveEndpointByRange(E, ranges[ranges.Count - 1], S);
            W("text length from the start to the last paragraph: {0} (true offset {1})", pre.GetText(-1).Length, starts[ranges.Count - 1]);
            // Chunked: sum of GetText over pieces of at most 50 paragraphs.
            sw.Restart(); int chunked = 0; var cur = doc.Clone(); cur.MoveEndpointByRange(E, cur, S);
            for (int k = 0; k < ranges.Count; k += 50) {
                int last = Math.Min(ranges.Count - 1, k + 49);
                var piece = ranges[k].Clone(); piece.MoveEndpointByRange(E, ranges[last], E);
                chunked += piece.GetText(-1).Length;
            }
            W("chunked read (50 paragraphs per call): {0} units in {1} ms", chunked, sw.ElapsedMilliseconds);
        }

        // Pages: own text patterns?
        var walker = u.RawViewWalker; var page = walker.GetFirstChildElement(el); int pages = 0, pageSum = 0, withText = 0; sw.Restart();
        while (page != null && pages < 200) {
            var body = walker.GetFirstChildElement(page);
            var ptp = (body ?? page).GetCurrentPattern(10014) as IUIAutomationTextPattern;
            if (ptp != null) { withText++; int len = ptp.DocumentRange.GetText(-1).Length; pageSum += len;
                if (pages < 3 || pages > 66) W("  page {0} '{1}': {2} units, rect top {3}, starts '{4}'", pages + 1, page.CurrentName, len, page.CurrentBoundingRectangle.top, Esc(ptp.DocumentRange.GetText(30), 30)); }
            pages++; page = walker.GetNextSiblingElement(page);
        }
        W("pages: {0}, with TextPattern {1}, sum of page texts {2} units ({3} ms)", pages, withText, pageSum, sw.ElapsedMilliseconds);

        // Where do RangeFromPoint hits and visible ranges lie? (inside the main story?)
        var b = el.CurrentBoundingRectangle;
        var vis = tp.GetVisibleRanges();
        W("visible ranges: {0}", vis.Length);
        for (int k = 0; k < vis.Length; k += Math.Max(1, vis.Length / 6)) {
            var v = vis.GetElement(k); int i = ranges.FindLastIndex(r => r.CompareEndpoints(S, v, S) <= 0);
            var enc = v.GetEnclosingElement();
            W("  [{0}] para #{1} '{2}' rects={3} enclosing={4} '{5}'", k, i, Esc(v.GetText(40), 40), ((v.GetBoundingRectangles() as double[]) ?? new double[0]).Length / 4, enc.CurrentControlType, Esc(enc.CurrentName, 30));
        }
        foreach (int frac in new[] { 10, 25, 50, 75, 95 }) {
            var pt = new tagPOINT { x = b.left + (b.right - b.left) / 2, y = b.top + (b.bottom - b.top) * frac / 100 };
            try {
                var hit = tp.RangeFromPoint(pt); hit.ExpandToEnclosingUnit(TextUnit.TextUnit_Word);
                int i = ranges.FindLastIndex(r => r.CompareEndpoints(S, hit, S) <= 0);
                bool inDoc = doc.CompareEndpoints(S, hit, S) <= 0 && doc.CompareEndpoints(E, hit, E) >= 0;
                var enc = hit.GetEnclosingElement();
                W("  RangeFromPoint y={0} ({1}%): word '{2}' in para #{3}, inside main range={4}, enclosing={5} '{6}'", pt.y, frac, Esc(hit.GetText(20).Trim(), 20), i, inDoc, enc.CurrentControlType, Esc(enc.CurrentName, 30));
            } catch (Exception x) { W("  RangeFromPoint y={0}: {1}", pt.y, x.Message); }
        }
        // Scrollbar position for orientation.
        var sp = el.GetCurrentPattern(10004) as IUIAutomationScrollPattern;
        if (sp != null) W("scroll: vertical {0:0.0}% (view {1:0.0}% of the document)", sp.CurrentVerticalScrollPercent, sp.CurrentVerticalViewSize);
    }
}

// The document window: the largest visible `_WwG` below Word's top-level window (there can be
// hidden ones too). Searching the UIA tree of the whole Word window instead took seconds and
// sometimes hit UIA's timeout.
public static class WordWindow {
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [System.Runtime.InteropServices.DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc f, IntPtr l);
    [System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [System.Runtime.InteropServices.DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [System.Runtime.InteropServices.DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    struct RECT { public int left, top, right, bottom; }
    public static IntPtr Document(long topLevel) {
        IntPtr best = IntPtr.Zero; long bestArea = -1;
        EnumChildWindows(new IntPtr(topLevel), (h, l) => {
            var c = new StringBuilder(32); GetClassName(h, c, 32);
            RECT r; if (c.ToString() == "_WwG" && IsWindowVisible(h) && GetWindowRect(h, out r)) {
                long area = (long)(r.right - r.left) * (r.bottom - r.top); if (area > bestArea) { bestArea = area; best = h; } }
            return true; }, IntPtr.Zero);
        if (best == IntPtr.Zero) throw new Exception("no visible _WwG window");
        return best;
    }
}
