using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;
using Windows.Graphics;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record ReaderControls(Button Play, Slider Position, NumberBox Speed, NumberBox Font, TextBlock Progress);
    private readonly TextBox script = new()
    {
        AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, PlaceholderText = "Type or paste your script…",
        MinHeight = 220, MaxLength = 64_000,
        IsSpellCheckEnabled = false, IsTextPredictionEnabled = false
    };
    private readonly DispatcherTimer readerTimer = new() { Interval = TimeSpan.FromMilliseconds(33) };
    private readonly TextBlock readerStatus = new() { TextAlignment = TextAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
    private Window? reader;
    private ScrollViewer? readerScroll;
    private TextBlock? readerText;
    private ReaderControls? consoleControls, readerControls;
    private long lastReaderTick;
    private double position, speed = 32, fontSize = 34;
    private bool syncing;

    private ScrollViewer ScriptPage()
    {
        AutomationProperties.SetName(script, "Private script, not saved");
        var scriptCount = RustyUi.Cell("0 / 32,000", numeric: true, muted: true);
        var open = Command("Open reader", OpenReader, true);
        var camera = Command("By camera", CenterReader);
        var clear = ActionButton("Clear…", async () =>
        {
            if (script.Text.Length > 0 && await ConfirmAsync("Clear script?", "This script has no saved copy in Stage.", "Clear"))
                script.Text = "";
        });
        void EnableReader()
        {
            bool hasText = !string.IsNullOrWhiteSpace(script.Text);
            open.IsEnabled = hasText;
            camera.IsEnabled = hasText;
            if (consoleControls != null) consoleControls.Play.IsEnabled = hasText;
            if (readerControls != null) readerControls.Play.IsEnabled = hasText;
        }
        readerTimer.Tick += (_, _) =>
        {
            if (readerScroll == null || readerScroll.ScrollableHeight <= 0) { PauseReader(); return; }
            long now = Environment.TickCount64;
            double seconds = Math.Clamp((now - lastReaderTick) / 1000d, 0, 0.25);
            lastReaderTick = now;
            Seek(position + seconds * speed / readerScroll.ScrollableHeight, false);
            if (position >= 1) PauseReader();
        };
        script.TextChanged += (_, _) =>
        {
            int count = script.Text.EnumerateRunes().Count();
            if (count > 32_000)
            {
                int length = script.Text.EnumerateRunes().Take(32_000).Sum(r => r.Utf16SequenceLength);
                script.Text = script.Text[..length];
                Notify("The reader accepts up to 32,000 characters.", InfoBarSeverity.Warning);
                return;
            }
            scriptCount.Text = $"{count:N0} / 32,000";
            if (readerText != null) readerText.Text = script.Text;
            EnableReader();
            Seek(0);
        };
        var composer = Card(Stack(RustyUi.Cells((Heading("Private script"), 1.5), (scriptCount, 1)),
            RustyUi.Toolbar(ActionButton("Import…", ImportScript), clear), script,
            Lines(Hint("Type, paste or drop one UTF-8 text or Markdown file. Edits pause and rewind."),
                Hint("Scripts stay in memory only. A Workset can save the path if you ask."))));
        readerStatus.Style = StyleFor("Caption");
        var playback = Card(Stack(RustyUi.Cells((Heading("Playback"), 1), (readerStatus, 1)),
            RustyUi.Toolbar(open, camera),
            Hint("By camera positions the private reader at the top of this screen without accessing your camera."),
            PlaybackBar(false), Hint("Speed is measured in points per second."),
            RustyUi.Inset(Lines(Wrap("Reader shortcuts"), Hint("Space · Play or pause     Home · Rewind     Esc · Close"),
                Hint("Scroll over the script to pause and seek.")))));
        EnableReader();
        composer.VerticalAlignment = playback.VerticalAlignment = VerticalAlignment.Top;
        var pageBody = Stack(RustyUi.Inset(Wrap(PrivacyNotice())), RustyUi.Pair(composer, playback, 736, 1.52));
        var scroll = new ScrollViewer { Content = pageBody, AllowDrop = true };
        scroll.SizeChanged += (_, args) => script.Height = Math.Clamp(args.NewSize.Height - 264, 220, 660);
        scroll.DragOver += (_, e) =>
        {
            if (busy || !e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.AcceptedOperation = DataPackageOperation.Copy;
            e.DragUIOverride.Caption = "Review a private script";
            e.Handled = true;
        };
        scroll.Drop += async (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            var deferral = e.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var items = await e.DataView.GetStorageItemsAsync();
                    if (items.Count > 64) throw new InvalidOperationException("Drop one text or Markdown file.");
                    await ReviewScript(items.Select(item => item.Path).ToArray());
                });
            }
            finally { deferral.Complete(); }
        };
        return scroll;
    }

    private async Task ImportScript()
    {
        string? path = await OpenFileAsync(".txt", ".md");
        if (path != null) await ReviewScript([path]);
    }

    private async Task ReviewScript(string[] inputs)
    {
        if (busy || choosing || stage?.Draft != null)
            throw new InvalidOperationException("Finish the current preview or selection before importing a script.");
        busy = true;
        script.IsReadOnly = true;
        UpdateOutput();
        try
        {
            var result = await CallAsync(new { op = "script", inputs });
            var text = result.GetString() ?? throw new InvalidOperationException("The script is empty.");
            string replace = script.Text.Length > 0 ? "This replaces the unsaved script. " : "";
            string open = reader != null ? "The open reader will also show the new script." : "The reader stays closed.";
            if (!await ConfirmAsync("Import private script?",
                $"{Path.GetFileName(inputs[0])} · {text.EnumerateRunes().Count():N0} characters\n\n{replace}{open} Playback will be paused and rewound.", "Import")) return;
            Seek(0);
            script.Text = text;
        }
        finally { script.IsReadOnly = false; busy = false; UpdateOutput(); }
        if (page != 2) GoTo(2);
    }

    private StackPanel PlaybackBar(bool inReader)
    {
        var seek = new Slider { Minimum = 0, Maximum = 1, StepFrequency = 0.001, Value = position, IsThumbToolTipEnabled = false };
        AutomationProperties.SetName(seek, "Script position");
        var controls = new ReaderControls(Command("Play", ToggleReader, true), seek,
            Number("Speed", speed, 5, 180), Number("Font size", fontSize, 18, 72), RustyUi.Cell("0%", numeric: true));
        if (inReader) readerControls = controls;
        else consoleControls = controls;
        seek.ValueChanged += (_, e) => { if (!syncing) Seek(e.NewValue); };
        controls.Speed.ValueChanged += (_, e) =>
        {
            if (syncing || !double.IsFinite(e.NewValue)) return;
            speed = e.NewValue;
            SyncPlayback();
        };
        controls.Font.ValueChanged += (_, e) =>
        {
            if (syncing || !double.IsFinite(e.NewValue)) return;
            fontSize = e.NewValue;
            if (readerText != null) readerText.FontSize = fontSize;
            SyncPlayback();
        };
        var buttons = RustyUi.Toolbar(controls.Play, Command("Rewind", () => Seek(0)));
        var numbers = RustyUi.Cells((controls.Speed, 1), (controls.Font, 1));
        var progress = RustyUi.Cells((seek, inReader ? 8 : 4), (controls.Progress, 1));
        if (inReader) buttons.Children.Add(Command("By camera", CenterReader));
        buttons.VerticalAlignment = VerticalAlignment.Bottom;
        SyncPlayback();
        return inReader ? Lines(RustyUi.Pair(buttons, numbers, 490, 1.22), progress) : Stack(buttons, progress, numbers);
    }

    private void OpenReader()
    {
        if (string.IsNullOrWhiteSpace(script.Text)) throw new InvalidOperationException("Enter a script first.");
        if (reader != null) { reader.Activate(); return; }
        reader = new Window { Title = "Rusty Stage — Private teleprompter" };
        bool excluded = MarkPrivate(WinRT.Interop.WindowNative.GetWindowHandle(reader));
        var body = new Grid { RowSpacing = 10, Padding = new(18, 8, 18, 10), RequestedTheme = ElementTheme.Dark };
        body.Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Black);
        body.RowDefinitions.Add(new RowDefinition());
        body.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        readerText = Wrap(script.Text);
        readerText.FontSize = fontSize;
        var scroll = new ScrollViewer
        {
            Content = readerText, VerticalScrollBarVisibility = ScrollBarVisibility.Hidden,
            VerticalScrollMode = ScrollMode.Enabled
        };
        readerScroll = scroll;
        scroll.SizeChanged += (_, _) =>
        {
            if (readerText != null) readerText.Margin = new(8, 8, 8, scroll.ActualHeight * 0.7);
            scroll.ChangeView(null, position * scroll.ScrollableHeight, null, true);
        };
        scroll.AddHandler(UIElement.PointerWheelChangedEvent, new PointerEventHandler((_, _) => PauseReader()), true);
        scroll.PointerPressed += (_, _) => PauseReader();
        scroll.ViewChanged += (_, _) =>
        {
            if (readerTimer.IsEnabled || scroll.ScrollableHeight <= 0) return;
            position = Math.Clamp(scroll.VerticalOffset / scroll.ScrollableHeight, 0, 1);
            SyncPlayback();
        };
        body.Children.Add(scroll);
        var controls = Lines(PlaybackBar(true), Hint(excluded ?
            "Private · share only Rusty Stage — Output" : "Capture exclusion unavailable · never share this window"));
        Grid.SetRow(controls, 1);
        body.Children.Add(controls);
        void Key(VirtualKey key, Action run)
        {
            var shortcut = new KeyboardAccelerator { Key = key };
            shortcut.Invoked += (_, args) => { args.Handled = true; run(); };
            body.KeyboardAccelerators.Add(shortcut);
        }
        Key(VirtualKey.Space, ToggleReader);
        Key(VirtualKey.Home, () => Seek(0));
        Key(VirtualKey.Escape, () => reader?.Close());
        reader.Content = body;
        reader.Closed += (_, _) =>
        {
            reader = null;
            readerText = null;
            readerScroll = null;
            readerControls = null;
            PauseReader();
        };
        var work = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        double scale = Root.XamlRoot.RasterizationScale;
        reader.AppWindow.Resize(new SizeInt32(Math.Min(work.Width, (int)(730 * scale)), Math.Min(work.Height, (int)(420 * scale))));
        if (reader.AppWindow.Presenter is OverlappedPresenter p)
        {
            p.IsAlwaysOnTop = true;
            p.PreferredMinimumWidth = Math.Min(work.Width, (int)(580 * scale));
            p.PreferredMinimumHeight = Math.Min(work.Height, (int)(290 * scale));
        }
        CenterReader();
        reader.Activate();
        if (!excluded) Notify("Windows capture exclusion is unavailable for the reader.", InfoBarSeverity.Warning);
    }

    private void CenterReader()
    {
        if (reader == null) { OpenReader(); return; }
        var work = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        reader.AppWindow.Move(new PointInt32(work.X + Math.Max(0, (work.Width - reader.AppWindow.Size.Width) / 2), work.Y));
    }

    private void SyncPlayback()
    {
        syncing = true;
        try
        {
            string status = reader == null ? "Reader closed" : readerTimer.IsEnabled ? "Playing" : position >= 1 ? "Finished" : "Paused";
            if (readerStatus.Text != status) readerStatus.Text = status;
            string progress = $"{position:P0}";
            void Sync(ReaderControls? controls)
            {
                if (controls == null) return;
                string action = readerTimer.IsEnabled ? "Pause" : position >= 1 ? "Replay" : "Play";
                if (!action.Equals(controls.Play.Content)) controls.Play.Content = action;
                if (controls.Progress.Text != progress) controls.Progress.Text = progress;
                controls.Position.Value = position;
                if (controls.Speed.Value != speed) controls.Speed.Value = speed;
                if (controls.Font.Value != fontSize) controls.Font.Value = fontSize;
            }
            Sync(consoleControls);
            Sync(readerControls);
        }
        finally { syncing = false; }
    }

    private void Seek(double target, bool pause = true)
    {
        if (pause) readerTimer.Stop();
        position = Math.Clamp(target, 0, 1);
        if (readerScroll != null) readerScroll.ChangeView(null, position * readerScroll.ScrollableHeight, null, true);
        SyncPlayback();
    }

    private void PauseReader()
    {
        readerTimer.Stop();
        SyncPlayback();
    }

    private void ToggleReader()
    {
        if (readerTimer.IsEnabled) { PauseReader(); return; }
        if (string.IsNullOrWhiteSpace(script.Text)) { Notify("Enter a script first."); return; }
        if (reader == null) OpenReader();
        if (position >= 1) Seek(0);
        lastReaderTick = Environment.TickCount64;
        readerTimer.Start();
        SyncPlayback();
    }
}
