using System.Globalization;
using LiveChartsRs.Native;
using LiveChartsRs.Win2D;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace LiveChartsRs.Win2D.Sample;

/// <summary>The sample: a list of charts on the left, the selected one on the right, its last event below.</summary>
public sealed partial class App : Application
{
    private static readonly (string Title, string? File)[] s_pages =
    [
        ("Lines (cartesian)", "Lines.Basic.json"),
        ("Doughnut (pie)", "Pies.Doughnut.json"),
        ("Polar", "Polar.Basic.json"),
        ("World map", "Maps.World.json"),
        ("Zoom and pan (wheel, drag, pinch)", "Lines.Zoom.json"),
        ("Gradients", "Design.LinearGradients.json"),
        ("Live updates (apply)", null),
    ];

    /// <summary>A line whose values the app appends through lvc_document_apply, once a second.</summary>
    private const string LiveSpec = """
        {"series": [{"type": "line", "id": "s", "values": [3, 5, 4, 6, 5, 7, 6], "geometrySize": 12}],
         "xAxes": [{"type": "axis", "name": "seconds"}]}
        """;

    private Window? _window;
    private ChartView? _chart;
    private TextBlock? _status;
    private DispatcherTimer? _timer;
    private readonly Random _random = new(7);
    private int _live;

    public App()
    {
        InitializeComponent();
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        var specs = Path.Combine(AppContext.BaseDirectory, "specs");
        ChartView.EnsureEngine();
        var world = Path.Combine(specs, "world.geojson");
        var hasWorld = File.Exists(world);
        if (hasWorld) ChartView.RegisterMap("world", File.ReadAllBytes(world));

        _chart = new ChartView();
        _status = new TextBlock { Margin = new Thickness(12, 6, 12, 8), Opacity = 0.7, TextTrimming = TextTrimming.CharacterEllipsis };
        _chart.ChartEvent += (_, e) => _status.Text = e.Json;
        _chart.PaintFailed += (_, e) => _status.Text = "paint failed: " + e.Message;

        var list = new ListView { Width = 260, SelectionMode = ListViewSelectionMode.Single };
        foreach (var (title, _) in s_pages) list.Items.Add(title);
        list.SelectionChanged += (_, _) =>
        {
            if (list.SelectedIndex < 0) return;
            var (title, file) = s_pages[list.SelectedIndex];
            Show(title, file, specs, hasWorld);
        };

        var grid = new Grid();
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Grid.SetRowSpan(list, 2);
        Grid.SetColumn(_chart, 1);
        Grid.SetColumn(_status, 1);
        Grid.SetRow(_status, 1);
        grid.Children.Add(list);
        grid.Children.Add(_chart);
        grid.Children.Add(_status);

        _window = new Window { Title = $"livecharts-rs on Win2D ({Lvc.EngineVersion})", Content = grid };
        _window.Closed += (_, _) => _chart.Close();
        _window.Activate();
        // --page <n> opens another page first
        var argv = Environment.GetCommandLineArgs();
        var page = Array.IndexOf(argv, "--page") is var at and >= 0 && at + 1 < argv.Length && int.TryParse(argv[at + 1], out var n) ? n : 0;
        list.SelectedIndex = Math.Clamp(page, 0, s_pages.Length - 1);

        // --check <file>: after 5 s, writes how many frames were painted and the status line, and exits (a launch check)
        if (Array.IndexOf(argv, "--check") is var c and >= 0 && c + 1 < argv.Length)
        {
            var report = argv[c + 1];
            var check = new DispatcherTimer { Interval = TimeSpan.FromSeconds(5) };
            check.Tick += (_, _) =>
            {
                check.Stop();
                File.WriteAllText(report, $"frames painted: {_chart.FramesPainted}; chart measured: {_chart.Chart?.IsMeasured}; status: {_status.Text}\n");
                Exit();
            };
            check.Start();
        }
    }

    private void Show(string title, string? file, string specs, bool hasWorld)
    {
        _timer?.Stop();
        try
        {
            if (file is null)
            {
                _chart!.Load(LiveSpec);
                _live = 7;
                _timer ??= new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
                _timer.Tick -= OnLiveTick;
                _timer.Tick += OnLiveTick;
                _timer.Start();
            }
            else
            {
                _chart!.Load(File.ReadAllText(Path.Combine(specs, file)), specs);
            }
            _status!.Text = file == "Maps.World.json" && !hasWorld
                ? "the world map was not found next to the app (build with -p:WorldGeoJson=<world.geojson>)"
                : title;
        }
        catch (LvcException e)
        {
            _status!.Text = $"{title}: {e.Message}";
        }
    }

    private void OnLiveTick(object? sender, object e)
    {
        if (_chart?.Document is null) return;
        var value = Math.Round(3 + _random.NextDouble() * 5, 1).ToString(CultureInfo.InvariantCulture);
        var ops = _live++ < 20
            ? $$"""{"op": "append", "target": "s", "values": [{{value}}]}"""
            : $$"""[{"op": "remove", "target": "s", "index": 0, "count": 1}, {"op": "append", "target": "s", "values": [{{value}}]}]""";
        _chart.Apply(ops);
    }
}
