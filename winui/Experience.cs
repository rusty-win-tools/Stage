using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Area(
        [property: JsonPropertyName("left")] double Left,
        [property: JsonPropertyName("top")] double Top,
        [property: JsonPropertyName("right")] double Right,
        [property: JsonPropertyName("bottom")] double Bottom);
    private sealed record Layer(string Label, Area Crop, Area Place, Area[] Masks,
        double Zoom, double[] Pan, bool Enabled, bool Spotlight);
    private sealed record Scene(string Name, Layer[] Layers, string Arrangement, int Dimming);
    private sealed record Draft(string Title, Layer Layer);
    private sealed record LayoutRegion(Area Place, bool Enabled);
    private sealed record LayoutPreview(LayoutRegion[] Regions, int Connected);
    private sealed record OutputState(string Mode, long Ticket, bool BlankKey, bool FreezeKey, bool PaintError,
        bool LiveEdits = false);
    private sealed record StageState(long Revision, string[] Names, int Active, Scene Scene,
        string?[] Connected, Draft? Draft, OutputState Output, bool Bound, LayoutPreview[] Layouts);
    private sealed record Transport(TextBlock Mode, Button Open, Button Live, Button Freeze, Button Blank);

    private static readonly JsonSerializerOptions StageJson = new() { PropertyNameCaseInsensitive = true };
    private readonly StackPanel presenter = Stack(), layouts = Stack();
    private readonly DispatcherTimer previewTimer = new() { Interval = TimeSpan.FromMilliseconds(200) };
    private readonly List<Transport> transports = [];
    private readonly List<(ListViewItem Row, TextBlock Status)> feedStatus = [];
    private readonly ScrollViewer presenterScroll = new();
    private StageState? stage;
    private OutputState output = new("Closed", 0, false, false, false);
    private TextBlock? outputHint, readiness;
    private CheckBox? liveEdits;
    private Image? preview;
    private int page, selected;
    private long sequence = -1;
    private bool busy, polling, ready, choosing, protectedConsole, outputCreated;

    [DllImport("user32.dll", EntryPoint = "SetPropW", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int SetProp(nint hwnd, string name, nint value);
    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern int SetWindowDisplayAffinity(nint hwnd, uint affinity);

    private static bool MarkPrivate(nint handle)
    {
        bool marked = SetProp(handle, "RustyStage.Private", handle) != 0;
        bool excluded = SetWindowDisplayAffinity(handle, 0x11) != 0;
        return marked && excluded;
    }

    private static T Read<T>(JsonElement data) where T : class =>
        data.Deserialize<T>(StageJson) ?? throw new InvalidOperationException("Reload the presenter.");

    private static StackPanel Stack(params UIElement[] items)
    {
        var box = new StackPanel { Spacing = 12 };
        foreach (var item in items) box.Children.Add(item);
        return box;
    }

    private static StackPanel Lines(params UIElement[] items)
    {
        var lines = Stack(items);
        lines.Spacing = 4;
        return lines;
    }

    private static TextBlock Hint(string text) => new()
    {
        Text = text, Style = StyleFor("Caption"), TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.None
    };

    private static TextBlock Wrap(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };
    private static NumberBox Number(string header, double value, double min, double max) => new()
    {
        Header = header, Minimum = min, Maximum = max, Value = value,
        HorizontalAlignment = HorizontalAlignment.Stretch,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact
    };

    private static Grid PreviewSurface(double heightRatio)
    {
        var surface = new Grid { Height = 280, Background = new SolidColorBrush(Microsoft.UI.Colors.Black) };
        surface.SizeChanged += (_, e) =>
        {
            if (e.NewSize.Width > 0) surface.Height = Math.Clamp(e.NewSize.Width * heightRatio, 156, 450);
        };
        return surface;
    }

    private static double Value(NumberBox box) => double.IsFinite(box.Value) ? box.Value :
        throw new InvalidOperationException("Complete all numeric fields.");

    private Button Command(string label, Action run, bool primary = false) =>
        ActionButton(label, () => { run(); return Task.CompletedTask; }, primary);

    private void BuildPages()
    {
        protectedConsole = MarkPrivate(Hwnd);
        ReceivePathsAsync = ReviewScript;
        CanClosePreviewAsync = async () =>
        {
            if (busy) return false;
            if (stage?.Draft == null && stage?.Bound != true && script.Text.Length == 0 && output.Mode == "Closed" && reader == null) return true;
            return await ConfirmAsync("End this session?",
                "Stage will stop capture, close the output and reader, and discard the private script and any unapplied draft.", "End session");
        };
        presenterScroll.Content = presenter;
        presenter.Children.Add(Caption("Opening your layouts…"));
        previewTimer.Tick += async (_, _) => await GuardAsync(Poll);
        AddPage("Presenter", "\uE7F4", presenterScroll, () => Show(0), OutputControls());
        AddPage("Layouts", "\uE8A9", new ScrollViewer { Content = layouts }, () => Show(1), OutputControls());
        AddPage("Teleprompter", "\uE8A5", ScriptPage(), () => Show(2), OutputControls());
        AddPage("Privacy & keys", "\uE72E", PrivacyPage(), () => Show(3), OutputControls());
        AddAccelerator(VirtualKey.P, VirtualKeyModifiers.Control, () => GoTo(2));
        AddAccelerator(VirtualKey.N, VirtualKeyModifiers.Control, async () =>
        {
            if (page == 0 && stage?.Draft == null && !choosing) await GuardAsync(() => Choose(null));
        });
        PresenterShortcuts();
    }

    private async Task Show(int destination)
    {
        if (destination != 0 && (stage?.Draft != null || busy))
        {
            GoTo(0);
            Notify("Finish the current action or cancel the private preview first.");
            return;
        }
        page = destination;
        if (stage == null)
        {
            if (busy) return;
            busy = true;
            try
            {
                stage = Read<StageState>(await CallAsync(new { op = "load" }));
                output = stage.Output;
                ready = false;
                sequence = -1;
                draftFrame = null;
                previewTimer.Start();
            }
            catch
            {
                presenter.Children.Clear();
                presenter.Children.Add(Card(Stack(Heading("Layouts unavailable"),
                    Wrap("Your layout file has not been overwritten. Check Stage’s local settings and retry."),
                    ActionButton("Retry", () => Show(0)))));
                throw;
            }
            finally { busy = false; }
        }
        if (page == 0 && stage.Draft == null) DrawPresenter(stage);
        else if (page == 0 && draftFrame == null && stage.Draft is { } draft) DrawEditor(stage, draft);
        if (page == 1) DrawLayouts(stage);
        UpdateOutput();
    }

    private Panel OutputControls()
    {
        Button Control(string caption, string hint, Func<Task> action)
        {
            var button = new Button { Content = caption };
            ToolTipService.SetToolTip(button, hint);
            button.Click += async (_, _) => await GuardAsync(action);
            return button;
        }
        var mode = RustyUi.Cell("Closed");
        AutomationProperties.SetLiveSetting(mode, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
        var strip = new Transport(mode,
            Control("Open output", "Toggle the separate Rusty Stage — Output window", () => Output(output.Mode == "Closed" ? "openOutput" : "closeOutput")),
            Control("Go live…", "Review all visible regions in Presenter before going live", () => Output("live")),
            Control("Freeze", "Hold the last presented frame", () => Output("freeze")),
            Control("Blank", "Cut to black, even while frozen", () => Output("blank")));
        strip.Live.Style = StyleFor("AccentButtonStyle");
        transports.Add(strip);
        UpdateOutput();
        var indicator = RustyUi.Inset(mode);
        indicator.Padding = new(10, 6, 10, 6);
        return RustyUi.Toolbar(indicator, strip.Open, strip.Live, strip.Freeze, strip.Blank);
    }

    private void UpdateOutput()
    {
        bool opened = output.Mode != "Closed";
        foreach (var strip in transports)
        {
            string mode = output.LiveEdits ? "Live · edits on" : output.Mode;
            if (strip.Mode.Text != mode) strip.Mode.Text = mode;
            string toggle = opened ? "Close output" : "Open output";
            if (!toggle.Equals(strip.Open.Content)) strip.Open.Content = toggle;
            strip.Open.IsEnabled = stage != null;
            strip.Live.IsEnabled = page == 0 && ready && !choosing && !busy && stage?.Draft == null &&
                output.Mode is "Blank" or "Frozen";
            strip.Freeze.IsEnabled = output.Mode == "Live";
            strip.Blank.IsEnabled = opened;
        }
        if (liveEdits != null)
        {
            liveEdits.IsEnabled = output.Mode != "Live" && !busy;
            if (output.Mode == "Live") liveEdits.IsChecked = output.LiveEdits;
        }
        if (outputHint != null)
        {
            string hint = output.PaintError ? "Output rendering failed and was blanked. Close and reopen the output." :
                !opened ? "Output opens black. Review the composition, then choose Go live." :
                $"{(output.BlankKey ? "Ctrl+Alt+B · Blank" : "Blank shortcut unavailable")}     " +
                $"{(output.FreezeKey ? "Ctrl+Alt+F · Freeze" : "Freeze shortcut unavailable")}     Esc in output · Blank";
            if (outputHint.Text != hint) outputHint.Text = hint;
        }
        if (readiness != null && !choosing && stage is { Draft: null } state)
        {
            var layers = state.Scene.Layers;
            string message = ready ? "Preview ready · all visible regions connected" :
                !layers.Any(layer => layer.Enabled) ? "Show a region to prepare the output." :
                layers.Where((layer, i) => layer.Enabled && state.Connected[i] == null).Any()
                    ? "Reconnect or hide disconnected regions to go live."
                    : "Waiting for visible regions. Check their status and review any changed crops.";
            if (readiness.Text != message) readiness.Text = message;
        }
    }

    private async Task Output(string op)
    {
        var state = stage;
        if (state == null) return;
        long ticket = output.Ticket;
        bool immediate = op == "live" && liveEdits?.IsChecked == true;
        if (op == "live")
        {
            if (busy || !ready || choosing || state.Draft != null || page != 0) return;
            var titles = state.Connected.Where((s, i) => s != null && state.Scene.Layers[i].Enabled).Distinct();
            string changes = immediate
                ? "Layout switches, visibility, zoom, spotlight and position changes will go live immediately, including other connected windows. Freeze or blank before private adjustments."
                : "Changes to the layout will blank output until you review it and choose Go live again.";
            if (!await ConfirmAsync("Go live with this layout?",
                $"{state.Scene.Name}\n{string.Join("\n", titles)}\n\n{changes}\n\nCheck title bars and changing content. Masks are fixed to the source. Share only Rusty Stage — Output.", "Go live")) return;
            if (!ReferenceEquals(state, stage) || !ready || ticket != output.Ticket || busy || choosing || page != 0) return;
        }
        if (op == "openOutput") outputCreated = true;
        output = Read<OutputState>(await CallAsync(new { op, revision = state.Revision, ticket, liveEdits = immediate }));
        UpdateOutput();
    }

    private async Task Change(object request, bool returnToPresenter = false, int? select = null)
    {
        if (busy) throw new InvalidOperationException("Wait for the current action to finish.");
        busy = true;
        UpdateOutput();
        try
        {
            stage = Read<StageState>(await CallAsync(request));
            output = stage.Output;
            if (select.HasValue) selected = select.Value;
            choosing = ready = false;
            sequence = -1;
            draftFrame = null;
            if (returnToPresenter && page != 0) GoTo(0);
            else if (stage.Draft is { } draft) DrawEditor(stage, draft);
            else if (page == 0) DrawPresenter(stage);
            else if (page == 1) DrawLayouts(stage);
        }
        finally { busy = false; UpdateOutput(); }
    }

    private async Task Poll()
    {
        var state = stage;
        if (state == null || polling || busy || (!outputCreated && !state.Bound && state.Draft == null)) return;
        polling = true;
        try
        {
            var result = await CallAsync(new { op = "poll", revision = state.Revision, sequence, preview = page == 0 && !choosing });
            if (!ReferenceEquals(state, stage)) return;
            if (result.GetProperty("output") is { ValueKind: JsonValueKind.Object } status)
            {
                output = Read<OutputState>(status);
                UpdateOutput();
            }
            var frame = result.GetProperty("frame");
            if (page != 0 || choosing || frame.ValueKind != JsonValueKind.Object) return;
            sequence = frame.GetProperty("sequence").GetInt64();
            if (state.Draft != null) { draftFrame?.Invoke(frame); return; }
            if (preview != null) Display(preview, frame.GetProperty("image"));
            int index = 0;
            foreach (var message in frame.GetProperty("rows").EnumerateArray())
            {
                if (index >= feedStatus.Count) break;
                var (row, statusText) = feedStatus[index++];
                string text = message.ToString();
                if (statusText.Text == text) continue;
                statusText.Text = text;
                AutomationProperties.SetHelpText(row, text);
            }
            ready = frame.GetProperty("ready").GetBoolean();
            UpdateOutput();
        }
        catch
        {
            previewTimer.Stop();
            ready = false;
            UpdateOutput();
            if (preview != null) preview.Source = null;
            presenter.Children.Insert(0, ActionButton("Reload presenter", () => { stage = null; return Show(0); }));
            await CallAsync(new { op = "blank" });
            throw;
        }
        finally { polling = false; }
    }

    private static void Display(Image target, JsonElement frame)
    {
        if (frame.ValueKind == JsonValueKind.Null) { target.Source = null; return; }
        int w = frame.GetProperty("width").GetInt32(), h = frame.GetProperty("height").GetInt32();
        if (target.Source is not WriteableBitmap bitmap || bitmap.PixelWidth != w || bitmap.PixelHeight != h)
            target.Source = bitmap = new WriteableBitmap(w, h);
        using var stream = bitmap.PixelBuffer.AsStream();
        stream.Write(frame.GetProperty("bgra").GetBytesFromBase64());
        bitmap.Invalidate();
    }

    private string PrivacyNotice() =>
        (protectedConsole ? "Capture exclusion is best effort." : "Console capture exclusion unavailable.") +
        " Share only Rusty Stage — Output, never the console, reader or display.";

    private ScrollViewer PrivacyPage()
    {
        static Border Keys(string title, params (string Key, string Action)[] mappings)
        {
            var entries = Stack(Heading(title));
            entries.Spacing = 8;
            foreach (var (key, action) in mappings)
                entries.Children.Add(RustyUi.Cells((Wrap(key), .76), (Hint(action), 1)));
            return Card(entries);
        }
        var privacy = Stack(
            Card(Stack(Heading("Before sharing"), Wrap(PrivacyNotice()),
                Hint("Open the output and select its black window in your meeting app. Drag the surface to move it, resize its edges or double-click to maximize. Check the composition before going live."))),
            Card(Stack(Heading("What can appear"),
                Wrap("Stage captures only the app windows you choose. Tabs, notifications and title bars can change. Never select an app that mirrors a private window."),
                RustyUi.Inset(Wrap("Masks stay fixed to the window, not the text. A resized source goes black until you review it. Dimming is not redaction.")),
                Hint("Freeze holds the last presented frame, even while editing. Blank cuts to black. Neither resumes live output. Blank before ending a share. Other apps may cache frames or ignore capture exclusion."))),
            Card(Stack(Heading("Stored locally"),
                Wrap("Layouts keep labels, visibility, crops, masks, zoom and placement. Reconnect sources after reopening."),
                Hint("Window identities, scripts and frames aren’t saved. Worksets can retain script paths you explicitly save."))));
        var shortcuts = Stack(
            Keys("While output is open", ("Ctrl+Alt+B", "Blank globally"), ("Ctrl+Alt+F", "Freeze globally"),
                ("Esc in output", "Blank the output")),
            Hint("Presenter shows if another app blocks a global shortcut. The output buttons still work."),
            Keys("Presenter", ("Ctrl+Shift+1…9", "Switch layouts"), ("Ctrl+N", "Add a source"),
                ("Ctrl+F", "Search the window picker"), ("Esc", "Leave the picker or cancel a draft"),
                ("Ctrl+D", "Duplicate the selected region"), ("Enter", "Edit crop and masks"),
                ("Delete", "Review removal"), ("Arrows", "Move a region"), ("Shift+arrows", "Resize a region"),
                ("S", "Spotlight only"), ("Shift+S", "Toggle spotlight inclusion")),
            Keys("Teleprompter", ("Ctrl+P", "Open Teleprompter"), ("Space in reader", "Play or pause"),
                ("Home in reader", "Rewind"), ("Esc in reader", "Close the reader")));
        return new ScrollViewer { Content = RustyUi.Pair(privacy, shortcuts, 720) };
    }

    private void DrawPresenter(StageState state)
    {
        choosing = ready = false;
        sequence = -1;
        presenter.Children.Clear();
        presenterScroll.ChangeView(null, 0, null, true);
        feedStatus.Clear();
        preview = null;
        readiness = null;
        liveEdits = null;
        pickerSearch = null;
        var scene = state.Scene;
        var layers = scene.Layers;
        var name = new ComboBox
        {
            HorizontalAlignment = HorizontalAlignment.Stretch,
            ItemsSource = state.Names, SelectedIndex = state.Active
        };
        AutomationProperties.SetName(name, "Current layout");
        ToolTipService.SetToolTip(name, $"{scene.Name} · Ctrl+Shift+{state.Active + 1}");
        name.SelectionChanged += async (_, _) =>
        {
            if (name.SelectedIndex >= 0 && name.SelectedIndex != state.Active)
                await GuardAsync(() => Change(new { op = "select", revision = state.Revision, index = name.SelectedIndex }));
        };
        var commands = RustyUi.Toolbar();
        if (layers.Length < 8)
        {
            var add = ActionButton("Add source…", () => Choose(null), true);
            ToolTipService.SetToolTip(add, "Choose a visible window (Ctrl+N)");
            commands.Children.Add(add);
        }
        if (state.Bound)
            commands.Children.Add(ActionButton("Disconnect all…", async () =>
            {
                if (await ConfirmAsync("Stop capture?", "Blank the output and disconnect every window in all layouts. Saved crops and masks are kept.", "Disconnect"))
                    await Change(new { op = "disconnect", revision = state.Revision });
            }));
        var selector = Row(new FontIcon { Glyph = "\uE8A9", FontSize = 18 }, name, RustyUi.Badge($"{layers.Length} / 8 regions"));
        presenter.Children.Add(RustyUi.Pair(selector, commands, 610, 1.16));
        outputHint = Hint("");
        presenter.Children.Add(Lines(Wrap(PrivacyNotice()), outputHint));
        if (layers.Length == 0)
        {
            presenter.Children.Add(RustyUi.Empty("\uE7F4", "This layout has no regions",
                "Use Add source (Ctrl+N) to choose a window. Crop its private preview and cover sensitive areas with solid masks before applying. Stage never records, transmits or saves frames. Reconnect each source after reopening."));
            UpdateOutput();
            return;
        }
        Button Arrange(string title, string mode, string hint)
        {
            var button = ActionButton(title,
                () => Change(new { op = "arrange", arrangement = mode, revision = state.Revision }), scene.Arrangement == mode);
            ToolTipService.SetToolTip(button, hint);
            AutomationProperties.SetName(button, scene.Arrangement == mode ? $"{title}, current arrangement" : title);
            return button;
        }
        var list = new ListView { MaxHeight = 220, SelectionMode = ListViewSelectionMode.Single };
        AutomationProperties.SetName(list, "Regions, back to front");
        var background = RegionCanvas(state, list);
        var snap = new CheckBox { Content = "Snap 5%", IsChecked = snapRegions };
        snap.Click += (_, _) => snapRegions = snap.IsChecked == true;
        liveEdits = new CheckBox { Content = Wrap("Send edits immediately when live"), IsChecked = output.LiveEdits };
        readiness = Hint("");
        var arrange = RustyUi.Toolbar(Arrange("Grid", "Grid", "Tile all regions evenly"),
            Arrange("Lead", "Spotlight", "Enlarge the first region"), Arrange("Inset", "Inset", "Layer regions over the first"),
            snap);
        if (scene.Arrangement == "Free") arrange.Children.Add(RustyUi.Badge("Freeform"));
        var composition = Card(Stack(arrange, background, Lines(readiness,
            Hint("Drag to move · lower-right corner to resize · Shift+click to include in spotlight · right-click for more")),
            RustyUi.Inset(Lines(liveEdits, Hint("Otherwise, layout edits blank the output. Private source previews always freeze live output.")))));
        var dim = Number("Dim others %", scene.Dimming, 0, 100);
        var applyDim = ActionButton("Set", () => Change(new { op = "dim", revision = state.Revision, dimming = (int)Value(dim) }));
        var clear = ActionButton("Clear spotlight", () => Change(new { op = "clear", revision = state.Revision }));
        clear.IsEnabled = layers.Any(layer => layer.Spotlight);
        var dimming = RustyUi.Toolbar(applyDim, clear);
        dimming.VerticalAlignment = VerticalAlignment.Bottom;
        var left = Stack(composition, Card(Stack(Lines(Heading("Spotlight"),
            Hint("Dimming is not redaction. Use masks to hide private content.")), RustyUi.Pair(dim, dimming, 348, .64))));
        static Grid Columns(string title, string masks, string zoom, bool header = false) =>
            RustyUi.Cells((RustyUi.Cell(title, muted: header), 2.3), (RustyUi.Cell(masks, true, header), 1),
                (RustyUi.Cell(zoom, true, header), 1));
        var columns = Columns("Back to front", "Masks", "Zoom", true);
        columns.Margin = new(12, 0, 14, 0);
        for (int i = 0; i < layers.Length; i++)
        {
            int id = i;
            var l = layers[i];
            var status = RustyUi.Cell(!l.Enabled ? "Hidden" : state.Connected[i] == null ? "Disconnected" : "Connecting…", muted: true);
            var title = $"{i + 1}  {(l.Spotlight ? "● " : "")}{l.Label}";
            var body = Lines(Columns(title, l.Masks.Length.ToString(), $"{l.Zoom:0.##}×"), status);
            var row = new ListViewItem { Content = body, Style = StyleFor("ResultItem"), ContextFlyout = RegionMenu(state, id) };
            AutomationProperties.SetName(row, $"Region {i + 1}: {l.Label}{(l.Spotlight ? ", in spotlight" : "")}, {l.Masks.Length} masks, zoom {l.Zoom:0.##}");
            AutomationProperties.SetHelpText(row, status.Text);
            feedStatus.Add((row, status));
            row.Tapped += async (_, _) =>
            {
                if (Pressed(VirtualKey.Shift)) await GuardAsync(() => EditRegion(state, id, "include"));
            };
            list.Items.Add(row);
        }
        var detail = Stack();
        list.SelectionChanged += (_, _) =>
        {
            if (list.SelectedIndex < 0) return;
            selected = list.SelectedIndex;
            detail.Children.Clear();
            detail.Children.Add(Inspector(state, selected));
            if (list.IsLoaded) list.ScrollIntoView(list.SelectedItem);
        };
        list.SelectedIndex = Math.Min(selected, layers.Length - 1);
        list.Loaded += (_, _) => list.ScrollIntoView(list.SelectedItem);
        var right = Card(Stack(Heading("Regions"), Lines(columns, list), detail));
        right.Padding = new(12);
        right.VerticalAlignment = VerticalAlignment.Top;
        presenter.Children.Add(RustyUi.Pair(left, right, 752, 1.5));
        UpdateOutput();
    }

    private MenuFlyout RegionMenu(StageState state, int index)
    {
        var layer = state.Scene.Layers[index];
        Task Edit(string op) => EditRegion(state, index, op);
        var more = new MenuFlyout();
        void Item(string text, Func<Task> run)
        {
            var item = new MenuFlyoutItem { Text = text };
            item.Click += async (_, _) => await GuardAsync(run);
            more.Items.Add(item);
        }
        Item("Spotlight only", () => Edit("spotlight"));
        Item(layer.Spotlight ? "Exclude from spotlight" : "Include in spotlight", () => Edit("include"));
        if (state.Connected[index] != null) Item("Crop & masks…", () => EditSource(state, index));
        Item("Connect another window…", () => Choose(index));
        if (index > 0)
        {
            Item("Move backward", () => Edit("earlier"));
            Item("Send to back", () => Edit("back"));
        }
        if (index < state.Scene.Layers.Length - 1)
        {
            Item("Move forward", () => Edit("later"));
            Item("Bring to front", () => Edit("front"));
        }
        if (state.Scene.Layers.Length < 8) Item("Duplicate region", () => Edit("duplicate"));
        Item("Remove…", () => Edit("remove"));
        return more;
    }

    private StackPanel Inspector(StageState state, int index)
    {
        var layer = state.Scene.Layers[index];
        Task Edit(string op) => EditRegion(state, index, op);
        var menu = IconButton("\uE712", "More region actions");
        menu.Flyout = RegionMenu(state, index);
        var crop = state.Connected[index] is string title
            ? ActionButton("Crop & masks…", () => StartDraft(state, title, index, null, 0))
            : ActionButton("Reconnect…", () => Choose(index), true);
        var edges = EdgeBoxes(layer.Place);
        var zoom = Number("Zoom ×", layer.Zoom, 1, 6);
        zoom.SmallChange = 0.1;
        var x = Number("Pan X %", layer.Pan[0] * 100, 0, 100);
        var y = Number("Pan Y %", layer.Pan[1] * 100, 0, 100);
        var reset = ActionButton("Reset zoom", () => Change(new
        {
            op = "transform", revision = state.Revision, index, place = layer.Place, zoom = 1, pan = new[] { 0.5, 0.5 }
        }));
        reset.VerticalAlignment = VerticalAlignment.Bottom;
        var apply = ActionButton("Apply transform", () => Change(new
        {
            op = "transform", revision = state.Revision, index, place = Edges(edges),
            zoom = Value(zoom), pan = new[] { Value(x) / 100, Value(y) / 100 }
        }), true);
        var transform = new Expander
        {
            Header = "Position and zoom", HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Content = Stack(Hint("Set region edges as percentages of the output."), EdgeFields(edges),
                Hint("Zoom and pan stay inside the approved crop."), RustyUi.Pair(zoom, reset, 220),
                RustyUi.Pair(x, y, 216), apply)
        };
        var details = Lines(Wrap($"{index + 1} · {layer.Label}"),
            Hint(state.Connected[index] ?? "Select the original window again."));
        var include = ActionButton(layer.Spotlight ? "Exclude" : "Include", () => Edit("include"));
        ToolTipService.SetToolTip(include, "Toggle this window in the spotlight (Shift+S)");
        return Stack(RustyUi.Inset(details),
            RustyUi.Toolbar(crop, ActionButton(layer.Enabled ? "Hide" : "Show", () => Edit("show")), menu),
            RustyUi.Toolbar(ActionButton("Spotlight only", () => Edit("spotlight")), include), transform);
    }

    private void DrawLayouts(StageState state)
    {
        layouts.Children.Clear();
        async Task NameLayout(string op, int? index = null)
        {
            if (busy || hostDialog) return;
            string current = index.HasValue ? state.Names[index.Value] : "";
            var name = new TextBox
            {
                Header = "Layout name", MaxLength = 48,
                Text = op == "copy" ? string.Concat(current.EnumerateRunes().Take(43)) + " copy" : current
            };
            var dialog = new ContentDialog
            {
                XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme,
                Title = op == "new" ? "New layout" : op == "copy" ? "Duplicate layout" : "Rename layout",
                PrimaryButtonText = "Save", CloseButtonText = "Cancel", Content = name
            };
            void Validate()
            {
                string value = name.Text.Trim();
                bool exists = state.Names.Where((_, i) => op != "rename" || i != index).Contains(value, StringComparer.OrdinalIgnoreCase);
                dialog.IsPrimaryButtonEnabled = value.Length > 0 && !exists;
                name.Header = exists ? "Layout name · already in use" : "Layout name";
            }
            name.TextChanged += (_, _) => Validate();
            Validate();
            hostDialog = true;
            try { if (await dialog.ShowAsync() != ContentDialogResult.Primary) return; }
            finally { hostDialog = false; }
            await Change(new { op, index, revision = state.Revision, name = name.Text }, op != "rename");
        }
        var create = ActionButton("New layout…", () => NameLayout("new"), true);
        create.IsEnabled = state.Names.Length < 9;
        layouts.Children.Add(Lines(Row(RustyUi.Badge($"{state.Names.Length} / 9"), RustyUi.Cell($"Active · {state.Scene.Name}"), create),
            Hint("Ctrl+Shift+1…9 switches layouts. Changes reach the output immediately if live edits are on."),
            Hint("Only layout settings are saved, not window identities, frames, scripts or live state. Reconnect after reopening.")));
        var cards = new List<Border>();
        for (int i = 0; i < state.Names.Length; i++)
        {
            int id = i;
            var data = state.Layouts[i];
            var map = new Canvas { Width = 160, Height = 90, Background = new SolidColorBrush(Microsoft.UI.Colors.Black) };
            AutomationProperties.SetName(map, $"Placement of regions in {state.Names[i]}");
            foreach (var region in data.Regions)
            {
                var area = region.Place;
                var block = new Border
                {
                    Width = Math.Max(1, map.Width * (area.Right - area.Left) - 2),
                    Height = Math.Max(1, map.Height * (area.Bottom - area.Top) - 2),
                    BorderThickness = new(1), BorderBrush = map.Background,
                    Background = (Brush)Application.Current.Resources["PreviewAccent"], Opacity = region.Enabled ? .85 : .22
                };
                Canvas.SetLeft(block, map.Width * area.Left + 1);
                Canvas.SetTop(block, map.Height * area.Top + 1);
                map.Children.Add(block);
            }
            var commands = RustyUi.Toolbar(ActionButton(id == state.Active ? "Presenter" : "Switch", () =>
                id == state.Active ? ShowPresenter() : Change(new { op = "select", revision = state.Revision, index = id }, true), id == state.Active),
                ActionButton("Rename…", () => NameLayout("rename", id)));
            if (state.Names.Length < 9) commands.Children.Add(ActionButton("Copy…", () => NameLayout("copy", id)));
            if (state.Names.Length > 1) commands.Children.Add(ActionButton("Delete…", async () =>
            {
                if (output.Mode == "Live") await Output("freeze");
                if (await ConfirmAsync("Delete layout?", $"Remove {state.Names[id]} and all its regions?", "Delete"))
                    await Change(new { op = "deleteLayout", index = id, revision = state.Revision });
            }));
            var name = RustyUi.Cell(state.Names[i]);
            name.Style = StyleFor("SectionTitle");
            var shortcut = RustyUi.Badge($"Ctrl+Shift+{i + 1}");
            var summary = Lines(name, Hint(data.Regions.Length == 0 ? "Add a source in Presenter." :
                $"{data.Connected} / {data.Regions.Length} linked · {data.Regions.Count(r => r.Enabled)} visible"), shortcut);
            FrameworkElement geometry = data.Regions.Length == 0
                ? RustyUi.Inset(Hint("No regions"))
                : new Viewbox { Child = map, Stretch = Stretch.Uniform, MaxHeight = 105 };
            var tile = Card(Stack(RustyUi.Cells((geometry, .9), (summary, 1)), commands));
            AutomationProperties.SetName(tile, id == state.Active ? $"{state.Names[i]}, active layout" : state.Names[i]);
            cards.Add(tile);
        }
        layouts.Children.Add(RustyUi.Tiles(cards, 352, 3));

        Task ShowPresenter() { GoTo(0); return Task.CompletedTask; }
    }

    partial void OnPreviewClosed()
    {
        previewTimer.Stop();
        readerTimer.Stop();
        reader?.Close();
    }
}
