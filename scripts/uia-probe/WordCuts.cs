// Which paragraphs read differently alone than inside a larger range?
using System;
using System.Collections.Generic;
using System.Linq;
using System.Text;
using UIAutomationClient;

public static class LongDoc4 {
    static StringBuilder O = new StringBuilder();
    static void W(string f, params object[] a) { O.AppendLine(a.Length == 0 ? f : string.Format(f, a)); }
    const TextPatternRangeEndpoint S = TextPatternRangeEndpoint.TextPatternRangeEndpoint_Start, E = TextPatternRangeEndpoint.TextPatternRangeEndpoint_End;
    const TextUnit PARA = TextUnit.TextUnit_Paragraph;
    static string Esc(string s, int n) { if (s == null) return "<null>"; var b = new StringBuilder(); foreach (char c in s) { if (c < 32) b.AppendFormat("\\x{0:X2}", (int)c); else b.Append(c); } s = b.ToString(); return s.Length > n ? s.Substring(0, n) + "…" : s; }

    public static string Run(long hwnd) {
        O.Clear();
        try { Inner(hwnd); } catch (Exception x) { W("!! {0}: {1}", x.GetType().Name, x.Message); }
        return O.ToString();
    }
    static void Inner(long hwnd) {
        var u = new CUIAutomation8Class();
        var el = u.ElementFromHandle(WordWindow.Document(hwnd));
        var doc = ((IUIAutomationTextPattern)el.GetCurrentPattern(10014)).DocumentRange;
        var p = doc.Clone(); p.MoveEndpointByRange(E, p, S);
        var paras = new List<IUIAutomationTextRange>(); var texts = new List<string>();
        for (int k = 0; k < 20000; k++) {
            var q = p.Clone(); q.ExpandToEnclosingUnit(PARA);
            if (paras.Count > 0 && q.CompareEndpoints(S, paras[paras.Count - 1], S) <= 0) break;
            paras.Add(q); texts.Add(q.GetText(-1));
            if (p.Move(PARA, 1) == 0) break;
        }
        foreach (int span in new[] { 3, 5, 10, 25, 50 }) {
            int shown = 0, count = 0;
            for (int k = 0; k + span <= paras.Count; k += 1) {
                var r = paras[k].Clone(); r.MoveEndpointByRange(E, paras[k + span - 1], E);
                string joined = r.GetText(-1); string concat = string.Concat(texts.Skip(k).Take(span));
                if (joined != concat) { count++; if (shown++ < 2) {
                    int i = 0; while (i < joined.Length && i < concat.Length && joined[i] == concat[i]) i++;
                    W("span {0} from #{1}: together {2} vs alone {3}; first difference at {4}: together '{5}' alone '{6}'", span, k, joined.Length, concat.Length, i, Esc(joined.Substring(Math.Max(0, i - 30), Math.Min(80, joined.Length - Math.Max(0, i - 30))), 80), Esc(concat.Substring(Math.Max(0, i - 30), Math.Min(80, concat.Length - Math.Max(0, i - 30))), 80)); } }
                if (span >= 10) k += span - 1;
            }
            W("span {0}: {1} mismatching windows", span, count);
            if (count > 0) break;
        }
        int bad = 0, diff = 0;
        for (int k = 0; k + 1 < paras.Count; k++) {
            var two = paras[k].Clone(); two.MoveEndpointByRange(E, paras[k + 1], E);
            string joined = two.GetText(-1), concat = texts[k] + texts[k + 1];
            if (joined != concat) {
                diff += concat.Length - joined.Length;
                if (bad++ < 5) {
                    W("#{0}+#{1}: alone {2}+{3} units, together {4}", k, k + 1, texts[k].Length, texts[k + 1].Length, joined.Length);
                    W("   alone   : '{0}' | '{1}'", Esc(texts[k], 70), Esc(texts[k + 1], 70));
                    W("   together: '{0}'", Esc(joined, 140));
                    var enc = paras[k].GetEnclosingElement();
                    W("   enclosing element of #{0}: {1} '{2}'", k, enc.CurrentControlType, Esc(enc.CurrentName, 40));
                }
            }
        }
        W("pairs that read differently together: {0}, units lost when read together (pairwise): {1}", bad, diff);
        // Single paragraph: is ExpandToEnclosingUnit's range text equal to that range sliced from its neighbours?
        int lonely = 0;
        for (int k = 1; k + 1 < paras.Count; k++) {
            var three = paras[k - 1].Clone(); three.MoveEndpointByRange(E, paras[k + 1], E);
            string t = three.GetText(-1);
            if (!t.Contains(texts[k])) { if (lonely++ < 3) W("para #{0} alone '{1}' is not inside its 3-paragraph read '{2}'", k, Esc(texts[k], 60), Esc(t, 120)); }
        }
        W("paragraphs whose own text is missing from the surrounding read: {0}", lonely);
    }
}
