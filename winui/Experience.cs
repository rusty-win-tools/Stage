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
    private readonly List<TextBlock> feedStatus = [];
    private readonly ScrollViewer presenterScroll = new();
    private StageState? stage;
    private OutputState output = new("Closed", 0, false, false, false);
    private TextBlock? outputHint;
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

    private static StackPanel Line(params UIElement[] items)
    {
        var row = Stack(items);
        row.Orientation = Orientation.Horizontal;
        row.Spacing = 8;
        return row;
    }

    private static Grid Split(FrameworkElement left, FrameworkElement right, int width)
    {
        var grid = new Grid { ColumnSpacing = 14 };
        grid.ColumnDefinitions.Add(new ColumnDefinition());
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(width) });
        Grid.SetColumn(right, 1);
        grid.Children.Add(left);
        grid.Children.Add(right);
        return grid;
    }

    private static TextBlock Wrap(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };
    private static NumberBox Number(string header, double value, double min, double max) => new()
    {
        Header = header, Width = 106, Minimum = min, Maximum = max, Value = value,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact
    };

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
                    Wrap("Your layout file has not been overwritten. Check the preview profile and retry."),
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

    private StackPanel OutputControls()
    {
        Button Control(string caption, Func<Task> action)
        {
            var button = new Button { Content = caption };
            button.Click += async (_, _) => await GuardAsync(action);
            return button;
        }
        var strip = new Transport(Label("Closed"), Control("Open output", () => Output(output.Mode == "Closed" ? "openOutput" : "closeOutput")),
            Control("Go live…", () => Output("live")), Control("Freeze", () => Output("freeze")), Control("Blank", () => Output("blank")));
        strip.Live.Style = StyleFor("AccentButtonStyle");
        transports.Add(strip);
        UpdateOutput();
        return Line(strip.Mode, strip.Open, strip.Live, strip.Freeze, strip.Blank);
    }

    private void UpdateOutput()
    {
        bool opened = output.Mode != "Closed";
        foreach (var strip in transports)
        {
            strip.Mode.Text = output.LiveEdits ? "Live · edits on" : output.Mode;
            strip.Open.Content = opened ? "Close output" : "Open output";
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
            outputHint.Text = output.PaintError ? "Output rendering failed and was blanked. Close and reopen the output." :
                !opened ? "The separate output opens black. Review the composition, then choose Go live." :
                $"{(output.BlankKey ? "Ctrl+Alt+B · Blank" : "Blank shortcut unavailable")}    " +
                $"{(output.FreezeKey ? "Ctrl+Alt+F · Freeze" : "Freeze shortcut unavailable")}    Esc in output · Blank";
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
                if (index < feedStatus.Count) feedStatus[index++].Text = message.ToString();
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

    private ScrollViewer PrivacyPage() => new()
    {
        Content = Stack(
            Card(Stack(Heading("Share only Rusty Stage — Output"), Wrap(PrivacyNotice()),
                Wrap("Open the black output and select that window in your meeting app. Review the composition, then go live. Drag the output to move it, resize its edges or double-click to maximize. Blank it before ending the share."))),
            Card(Stack(Heading("What can appear"),
                Wrap("Stage captures only the app windows you choose. Content, tabs, notifications and title bars can change. Never use a source that mirrors private windows. Masks stay fixed to the source, not the text. A resized source goes black until you review it."),
                Wrap("Freeze holds the last presented frame, even while you edit the preview. Blank cuts to black. Neither resumes live output. Other sharing tools may cache frames or ignore capture exclusion."))),
            Card(Stack(Heading("Stored locally"),
                Wrap("Layouts keep labels, visibility, crops, masks, zoom and placement. They do not store window identities, scripts or frames. Reconnect sources after reopening. Worksets can retain script paths you explicitly save."))),
            Card(Stack(Heading("Keyboard"),
                Wrap("Ctrl+Alt+B blanks and Ctrl+Alt+F freezes while output is open. Check the Presenter page for conflicts. Esc in the output blanks it."),
                Wrap("Ctrl+N adds a source. Ctrl+D duplicates. Enter edits crop and masks. Delete removes. Arrows move; Shift+arrows resize. S spotlights; Shift+S toggles inclusion."),
                Wrap("Ctrl+Shift+1…9 switches layouts. Ctrl+F searches the picker. Ctrl+P opens Teleprompter. Space, Home and Esc in the reader play or pause, rewind and close."))))
    };

    private void DrawPresenter(StageState state)
    {
        choosing = ready = false;
        sequence = -1;
        presenter.Children.Clear();
        presenterScroll.ChangeView(null, 0, null, true);
        feedStatus.Clear();
        preview = null;
        liveEdits = null;
        pickerSearch = null;
        var scene = state.Scene;
        var layers = scene.Layers;
        var name = new ComboBox { Width = 190, ItemsSource = state.Names, SelectedIndex = state.Active };
        AutomationProperties.SetName(name, "Current layout");
        name.SelectionChanged += async (_, _) =>
        {
            if (name.SelectedIndex >= 0 && name.SelectedIndex != state.Active)
                await GuardAsync(() => Change(new { op = "select", revision = state.Revision, index = name.SelectedIndex }));
        };
        var commands = Line();
        if (state.Bound)
            commands.Children.Add(ActionButton("Disconnect all…", async () =>
            {
                if (await ConfirmAsync("Stop capture?", "Blank the output and disconnect every window in all layouts. Saved crops and masks are kept.", "Disconnect"))
                    await Change(new { op = "disconnect", revision = state.Revision });
            }));
        if (layers.Length < 8) commands.Children.Add(ActionButton("Add source…", () => Choose(null), true));
        presenter.Children.Add(Row(name, Caption($"{layers.Length} / 8 regions"), commands));
        outputHint = Wrap("");
        presenter.Children.Add(Stack(Wrap(PrivacyNotice()), outputHint));
        UpdateOutput();
        if (layers.Length == 0)
        {
            presenter.Children.Add(Card(Stack(Heading("Prepare a private composition"),
                Wrap("Choose an app window, crop its image and draw solid masks over private areas. Stage does not record, transmit or save frames. You reconnect each source when reopening."),
                ActionButton("Choose a window…", () => Choose(null), true))));
            return;
        }
        Button Arrange(string title, string mode) => ActionButton(title,
            () => Change(new { op = "arrange", arrangement = mode, revision = state.Revision }), scene.Arrangement == mode);
        var list = new ListView { MaxHeight = 200, SelectionMode = ListViewSelectionMode.Single };
        AutomationProperties.SetName(list, "Regions, back to front");
        var background = RegionCanvas(state, list);
        var snap = new CheckBox { Content = "Snap 5%", IsChecked = snapRegions };
        snap.Click += (_, _) => snapRegions = snap.IsChecked == true;
        liveEdits = new CheckBox { Content = "Allow immediate layout changes on Go live", IsChecked = output.LiveEdits };
        var dim = Number("Dim others %", scene.Dimming, 0, 100);
        var left = Stack(Line(Arrange("Grid", "Grid"), Arrange("Lead", "Spotlight"), Arrange("Inset", "Inset"), snap),
            background, Wrap("Drag to move · pull a corner to resize · Shift+click to spotlight · right-click for region actions"),
            liveEdits, Wrap("Otherwise, edits blank live output. Private source previews always freeze it."),
            Heading("Spotlight"), Wrap("Dimming is not redaction. Use masks to hide private content."),
            Line(dim, ActionButton("Set", () => Change(new { op = "dim", revision = state.Revision, dimming = (int)Value(dim) })),
                ActionButton("Clear", () => Change(new { op = "clear", revision = state.Revision }))));
        for (int i = 0; i < layers.Length; i++)
        {
            int id = i;
            var l = layers[i];
            var status = Caption(!l.Enabled ? "Hidden" : state.Connected[i] == null ? "Disconnected" : "Connecting…");
            feedStatus.Add(status);
            var body = Stack(Label($"{i + 1}   {(l.Spotlight ? "● " : "")}{l.Label}"), status);
            body.Spacing = 2;
            var row = new ListViewItem { Content = body, ContextFlyout = RegionMenu(state, id) };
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
        };
        list.SelectedIndex = Math.Min(selected, layers.Length - 1);
        var right = Card(Stack(Heading("Regions"), list, detail));
        right.Padding = new(14);
        presenter.Children.Add(Split(left, right, 300));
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
        var transform = new Expander
        {
            Header = "Position and zoom", HorizontalAlignment = HorizontalAlignment.Stretch,
            Content = Stack(Line(edges[0], edges[1]), Line(edges[2], edges[3]),
                Line(zoom, ActionButton("Reset zoom", () => Change(new
                {
                    op = "transform", revision = state.Revision, index, place = layer.Place, zoom = 1, pan = new[] { 0.5, 0.5 }
                }))), Line(x, y),
                ActionButton("Apply transform", () => Change(new
                {
                    op = "transform", revision = state.Revision, index, place = Edges(edges),
                    zoom = Value(zoom), pan = new[] { Value(x) / 100, Value(y) / 100 }
                })))
        };
        return Stack(Caption(state.Connected[index] ?? "Select the original window again."),
            Line(crop, ActionButton(layer.Enabled ? "Hide" : "Show", () => Edit("show")), menu),
            Line(ActionButton("Spotlight only", () => Edit("spotlight")),
                ActionButton(layer.Spotlight ? "Exclude" : "Include", () => Edit("include"))),
            Caption($"{layer.Masks.Length} masks · {layer.Zoom:0.##}× zoom"), transform);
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
        layouts.Children.Add(Card(Stack(Row(new FontIcon { Glyph = "\uE73E" }, Label($"Active · {state.Scene.Name}"), create),
            Wrap("Ctrl+Shift+1…9 switches layouts. Changes affect output if immediate live edits are on. Only layout settings are stored. Window identities, images, scripts and live state are not saved."))));
        for (int i = 0; i < state.Names.Length; i++)
        {
            int id = i;
            var data = state.Layouts[i];
            var map = new Canvas { Width = 96, Height = 54, Background = new SolidColorBrush(Microsoft.UI.Colors.Black) };
            foreach (var region in data.Regions)
            {
                var area = region.Place;
                var block = new Border
                {
                    Width = Math.Max(1, map.Width * (area.Right - area.Left) - 2),
                    Height = Math.Max(1, map.Height * (area.Bottom - area.Top) - 2),
                    Background = (Brush)Application.Current.Resources["PreviewAccent"], Opacity = region.Enabled ? .85 : .22
                };
                Canvas.SetLeft(block, map.Width * area.Left + 1);
                Canvas.SetTop(block, map.Height * area.Top + 1);
                map.Children.Add(block);
            }
            var commands = Line(ActionButton(id == state.Active ? "Current" : "Switch", () =>
                id == state.Active ? ShowPresenter() : Change(new { op = "select", revision = state.Revision, index = id }, true)),
                ActionButton("Rename…", () => NameLayout("rename", id)));
            if (state.Names.Length < 9) commands.Children.Add(ActionButton("Copy…", () => NameLayout("copy", id)));
            if (state.Names.Length > 1) commands.Children.Add(ActionButton("Delete…", async () =>
            {
                if (output.Mode == "Live") await Output("freeze");
                if (await ConfirmAsync("Delete layout?", $"Remove {state.Names[id]} and all its regions?", "Delete"))
                    await Change(new { op = "deleteLayout", index = id, revision = state.Revision });
            }));
            layouts.Children.Add(Card(Row(map, Stack(Label($"{i + 1} · {state.Names[i]}"),
                Caption($"{data.Connected} / {data.Regions.Length} linked")), commands)));
        }

        Task ShowPresenter() { GoTo(0); return Task.CompletedTask; }
    }

    partial void OnPreviewClosed()
    {
        previewTimer.Stop();
        readerTimer.Stop();
        reader?.Close();
    }
}
