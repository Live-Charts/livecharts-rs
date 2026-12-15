using LiveChartsRs.Native;

namespace LiveChartsRs.Native.Conformance;

/// <summary>
/// Checks of the bindings themselves, before the corpus: statuses as exceptions, handles (disposal, a chart outliving
/// its document), events (the drain and the per-document event), host functions (a result, a failure, re-entry).
/// </summary>
internal static class BindingChecks
{
    private const string Spec =
        "{\"series\": [{\"type\": \"column\", \"id\": \"s\", \"name\": \"Mary\", \"values\": [1250, 5000, 4200]}]," +
        " \"yAxes\": [{\"type\": \"axis\", \"labeler\": \"@kilo\"}]}";

    private static int s_failures, s_checks;

    private static void Expect(string what, bool ok)
    {
        s_checks++;
        if (ok) return;
        s_failures++;
        Console.WriteLine($"FAIL binding check: {what}");
    }

    private static LvcStatus? StatusOf(Action action)
    {
        try
        {
            action();
            return LvcStatus.Ok;
        }
        catch (LvcException e)
        {
            return e.Status;
        }
        catch (Exception)
        {
            return null;
        }
    }

    public static int Run(TextTable texts)
    {
        Expect("the library implements API 0.2", Lvc.ApiVersion == Lvc.BindingApiVersion);
        Expect("a second Initialize is AlreadyInitialized", StatusOf(() => Lvc.Initialize()) == LvcStatus.AlreadyInitialized);
        Expect("an invalid spec is LvcStatus.Spec",
            StatusOf(() => LvcDocument.Load("{\"series\": [{\"type\": \"nope\"}]}").Dispose()) == LvcStatus.Spec);
        Expect("invalid JSON is LvcStatus.Spec", StatusOf(() => LvcDocument.Load("{").Dispose()) == LvcStatus.Spec);
        Expect("a spec naming an unregistered function is LvcStatus.Spec",
            StatusOf(() => LvcDocument.Load(Spec).Dispose()) == LvcStatus.Spec);

        // host functions: a result, then re-entry from inside the callback (BUSY), then a failing one
        var calls = 0;
        string? args = null;
        LvcStatus? reentry = null;
        Lvc.RegisterFunction("kilo", json =>
        {
            calls++;
            args ??= json;
            reentry ??= StatusOf(() => Lvc.SetClock(0));
            return LvcValue.FromText("k");
        });
        Lvc.SetClock(0);
        var doc = LvcDocument.Load(Spec, new LvcLoadOptions { NoAnimations = true });
        var received = new List<string>();
        doc.EventRaised += e => received.Add(e.Json);
        var chart = doc.Charts[0];
        Expect("one chart, spec id chart0", doc.ChartCount == 1 && chart.Id == "chart0");
        Expect("FindChart: an unknown id is null", doc.FindChart("nope") is null);
        Expect("FindChart: chart0", ReferenceEquals(doc.FindChart("chart0"), chart));
        chart.Resize(400, 300);
        Expect("not measured before the first measure", !chart.IsMeasured);
        chart.Measure();
        Expect("measured", chart.IsMeasured);
        Expect("the labeler ran", calls > 0 && args is not null && args.Contains("\"value\"", StringComparison.Ordinal));
        Expect("a call from a host function is LvcStatus.Busy", reentry == LvcStatus.Busy);
        Expect("a frame", chart.Frame() && chart.Buffer.Length > 4 && chart.Buffer[0] == 1 && chart.Buffer[1] == 2);
        Expect("the frame is current", !chart.Frame());

        // events: the drain delivers them to the document
        Lvc.PollEvents();
        received.Clear();
        chart.Pointer(LvcPointerKind.Move, 200, 150);
        var polled = Lvc.PollEvents();
        Expect("a move raises events, drained by PollEvents", polled > 0 && received.Count == polled);
        Expect("pointerMove reaches the document", received.Exists(j => j.Contains("\"pointerMove\"", StringComparison.Ordinal)));

        // updates: a result, and a failing operation
        Expect("apply returns null for an append", doc.Apply("{\"op\": \"append\", \"target\": \"s\", \"values\": [4]}") == "null");
        Expect("an invalid operation is LvcStatus.Update", StatusOf(() => doc.Apply("{\"op\": \"nope\"}")) == LvcStatus.Update);
        Expect("pixelsToData returns a point",
            doc.Apply("{\"op\": \"command\", \"target\": \"chart0\", \"name\": \"pixelsToData\", \"args\": {\"point\": [200, 150]}}").StartsWith('['));

        // handles: disposal invalidates the charts; disposing twice is fine
        doc.Dispose();
        doc.Dispose();
        Expect("a chart of a disposed document throws ObjectDisposedException", ThrowsDisposed(() => chart.Frame()));
        Expect("apply on a disposed document throws ObjectDisposedException", ThrowsDisposed(() => doc.Apply("[]")));

        // a failing host function: the label is empty and the message is logged
        Lvc.RegisterFunction("kilo", _ => throw new InvalidOperationException("no labels today"));
        using (var failing = LvcDocument.Load(Spec, new LvcLoadOptions { NoAnimations = true }))
        {
            Expect("a failing host function does not fail the measure",
                StatusOf(() => failing.Charts[0].Measure()) == LvcStatus.Ok && failing.Charts[0].Frame());
        }
        Lvc.RegisterFunction("kilo", null);
        Expect("an unregistered function fails the load again", StatusOf(() => LvcDocument.Load(Spec).Dispose()) == LvcStatus.Spec);
        Lvc.PollEvents();
        Lvc.UseRealClock();
        texts.ResetMisses();

        Console.WriteLine($"binding checks: {s_checks - s_failures} of {s_checks} pass");
        return s_failures;
    }

    private static bool ThrowsDisposed(Action action)
    {
        try
        {
            action();
            return false;
        }
        catch (ObjectDisposedException)
        {
            return true;
        }
    }
}
