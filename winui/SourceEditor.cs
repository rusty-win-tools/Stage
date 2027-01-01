using System.Text.Json;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record Source(int Index, string Title, string App);
    private Action<JsonElement>? draftFrame;
    private TextBox? pickerSearch;

    private static NumberBox[] EdgeBoxes(Area area) =>
    [
        Number("Left %", area.Left * 100, 0, 100), Number("Top %", area.Top * 100, 0, 100),
        Number("Right %", area.Right * 100, 0, 100), Number("Bottom %", area.Bottom * 100, 0, 100)
    ];

    private static Grid EdgeFields(NumberBox[] boxes) => RustyUi.Tiles(boxes, 102, 2);

    private static Area Edges(NumberBox[] boxes)
    {
        var area = new Area(Value(boxes[0]) / 100, Value(boxes[1]) / 100,
            Value(boxes[2]) / 100, Value(boxes[3]) / 100);
        if (area.Left >= area.Right || area.Top >= area.Bottom)
            throw new InvalidOperationException("Keep the right and bottom edges beyond the left and top.");
        return area;
    }

    private async Task Choose(int? index, bool duplicate = false)
    {
        var state = stage;
        if (busy || choosing || state == null || state.Draft != null) return;
        if ((index == null || duplicate) && state.Scene.Layers.Length >= 8)
        {
            Notify("Use up to eight regions. Remove one or create another layout first.");
            return;
        }
        if (output.Mode == "Live") await Output("freeze");
        if (!ReferenceEquals(stage, state) || busy) return;
        choosing = true;
        ready = false;
        UpdateOutput();
        var query = new TextBox { PlaceholderText = "Filter by app or title" };
        pickerSearch = query;
        AutomationProperties.SetName(query, "Filter available app windows");
        ToolTipService.SetToolTip(query, "Search visible windows (Ctrl+F)");
        query.Loaded += (_, _) => query.Focus(FocusState.Keyboard);
        var status = Hint("Listing visible, unprotected windows…");
        var list = new ListView { MaxHeight = 390, SelectionMode = ListViewSelectionMode.Single };
        AutomationProperties.SetName(list, "Visible windows");
        long picker = 0;
        Source[] sources = [];
        static Grid Columns(string title, string app, bool header = false) =>
            RustyUi.Cells((RustyUi.Cell(title, muted: header), 1.75), (RustyUi.Cell(app, muted: true), 1));
        var columns = Columns("Window title", "App", true);
        columns.Margin = new(12, 0, 14, 0);
        var table = Lines(columns, list);
        table.Visibility = Visibility.Collapsed;
        var review = Lines(Hint("Select a window to check its title and app before capture."));
        var start = ActionButton("Private preview…", async () =>
        {
            if ((list.SelectedItem as ListViewItem)?.Tag is not Source source)
                throw new InvalidOperationException("Select a window first.");
            await StartDraft(state, source.Title, index, source.Index, picker, duplicate);
        }, true);
        start.IsEnabled = false;
        list.SelectionChanged += (_, _) =>
        {
            var selected = (list.SelectedItem as ListViewItem)?.Tag as Source;
            start.IsEnabled = selected != null;
            review.Children.Clear();
            if (selected == null)
            {
                review.Children.Add(Hint("Select a window to check its title and app before capture."));
                return;
            }
            var title = Wrap(selected.Title);
            title.MaxLines = 4;
            title.TextTrimming = TextTrimming.CharacterEllipsis;
            ToolTipService.SetToolTip(title, selected.Title);
            review.Children.Add(title);
            review.Children.Add(Hint(selected.App));
        };
        void Filter()
        {
            list.Items.Clear();
            foreach (var source in sources.Where(s =>
                $"{s.App}  {s.Title}".Contains(query.Text.Trim(), StringComparison.OrdinalIgnoreCase)))
            {
                var row = new ListViewItem { Tag = source, Style = StyleFor("ResultItem"), Content = Columns(source.Title, source.App) };
                AutomationProperties.SetName(row, $"{source.Title} · {source.App}");
                ToolTipService.SetToolTip(row, $"{source.Title}\n{source.App}");
                list.Items.Add(row);
            }
            table.Visibility = ShowIf(list.Items.Count > 0);
            status.Text = sources.Length == 0 ? "No windows available. Restore a visible, unprotected window and refresh." :
                list.Items.Count == 0 ? "No matches. Try another app or clear the filter." :
                $"{list.Items.Count} of {sources.Length} visible windows · listing titles does not start capture";
        }
        query.TextChanged += (_, _) => Filter();
        async Task Refresh()
        {
            status.Text = "Listing visible, unprotected windows…";
            list.Items.Clear();
            table.Visibility = Visibility.Collapsed;
            sources = [];
            var result = await CallAsync(new { op = "sources", revision = state.Revision, host = Environment.ProcessId });
            picker = result.GetProperty("picker").GetInt64();
            sources = Read<Source[]>(result.GetProperty("entries"));
            Filter();
        }
        presenter.Children.Clear();
        presenterScroll.ChangeView(null, 0, null, true);
        var choices = Card(Stack(Heading(duplicate ? "Duplicate a region" : index == null ? "Add a source" : "Reconnect a region"),
            Row(new FontIcon { Glyph = "\uE721", FontSize = 16 }, query, ActionButton("Refresh", Refresh)), status, table));
        var details = Card(Stack(Heading("Selected window"), RustyUi.Inset(review),
            Wrap("Only the window you confirm is captured. The private console and reader are excluded."),
            Hint("Never select an app mirroring a private window. Starting a private preview freezes live output."),
            RustyUi.Toolbar(start, Command("Cancel", () => DrawPresenter(state)))));
        choices.VerticalAlignment = details.VerticalAlignment = VerticalAlignment.Top;
        presenter.Children.Add(RustyUi.Pair(choices, details, 750, 1.45));
        await Refresh();
    }

    private async Task StartDraft(StageState state, string title, int? index, int? source, long picker, bool duplicate = false)
    {
        if (!await ConfirmAsync("Preview this window privately?",
            $"{title}\n\nStage freezes live output before capturing the full selected window locally so you can set a crop and masks. The content may change. No frames are saved.\n\n{PrivacyNotice()}", "Start preview")) return;
        if (output.Mode == "Live") await Output("freeze");
        await Change(new { op = "draft", revision = state.Revision, index, source, picker, duplicate },
            select: duplicate ? state.Scene.Layers.Length : index ?? state.Scene.Layers.Length);
    }

    private void DrawEditor(StageState state, Draft draft)
    {
        presenter.Children.Clear();
        presenterScroll.ChangeView(null, 0, null, true);
        var layer = draft.Layer;
        var source = new Image { Stretch = Stretch.Uniform };
        AutomationProperties.SetName(source, "Private full-window preview");
        var overlay = new Canvas { Background = new SolidColorBrush(Colors.Transparent) };
        var surface = PreviewSurface(.68);
        surface.Children.Add(source);
        surface.Children.Add(overlay);
        var label = new TextBox { Header = "Saved region label", MaxLength = 64, Text = layer.Label };
        var status = Hint("Waiting for the first full window frame…");
        var count = RustyUi.Cell("", numeric: true, muted: true);
        var appliedCrop = Hint("");
        var tool = new ComboBox { ItemsSource = new[] { "Set crop", "Draw mask" }, Width = 144, SelectedIndex = 0 };
        AutomationProperties.SetName(tool, "Drag action");
        var approved = new CheckBox { Content = Wrap("I reviewed this window size, crop and all masks"), IsEnabled = false };
        var edges = EdgeBoxes(layer.Crop);
        var masks = layer.Masks.ToList();
        var crop = layer.Crop;
        bool resetZoom = false;
        int[]? size = null;
        Point? anchor = null;
        Area? dragging = null;
        var undo = new Button { Content = "Undo mask" };
        undo.Click += (_, _) =>
        {
            if (masks.Count == 0) return;
            masks.RemoveAt(masks.Count - 1);
            approved.IsChecked = false;
            Draw();
        };

        Rect Fit()
        {
            if (source.Source is not Microsoft.UI.Xaml.Media.Imaging.WriteableBitmap bitmap) return default;
            double scale = Math.Min(overlay.ActualWidth / bitmap.PixelWidth, overlay.ActualHeight / bitmap.PixelHeight);
            double w = scale * bitmap.PixelWidth, h = scale * bitmap.PixelHeight;
            return new((overlay.ActualWidth - w) / 2, (overlay.ActualHeight - h) / 2, w, h);
        }
        void Draw()
        {
            overlay.Children.Clear();
            count.Text = $"{masks.Count} / 16 masks";
            undo.IsEnabled = masks.Count > 0;
            appliedCrop.Text = $"Crop: {crop.Right - crop.Left:P1} wide × {crop.Bottom - crop.Top:P1} high · {(resetZoom ? 1 : layer.Zoom):0.##}× zoom";
            var rect = Fit();
            if (rect.Width <= 0 || rect.Height <= 0) return;
            void Box(Area area, bool mask, bool shade = false, bool zoom = false)
            {
                if (area.Right <= area.Left || area.Bottom <= area.Top) return;
                var box = new Border
                {
                    Width = rect.Width * (area.Right - area.Left), Height = rect.Height * (area.Bottom - area.Top),
                    BorderThickness = new Thickness(shade ? 0 : zoom ? 1 : 2),
                    BorderBrush = new SolidColorBrush(mask ? Colors.Orange : zoom ? Colors.White : Colors.DeepSkyBlue),
                    Background = new SolidColorBrush(mask || shade ? Colors.Black : Colors.Transparent),
                    Opacity = shade ? .65 : 1, IsHitTestVisible = false
                };
                Canvas.SetLeft(box, rect.X + rect.Width * area.Left);
                Canvas.SetTop(box, rect.Y + rect.Height * area.Top);
                overlay.Children.Add(box);
            }
            var focus = tool.SelectedIndex == 0 && dragging != null ? dragging : crop;
            Box(new(0, 0, 1, focus.Top), false, shade: true);
            Box(new(0, focus.Bottom, 1, 1), false, shade: true);
            Box(new(0, focus.Top, focus.Left, focus.Bottom), false, shade: true);
            Box(new(focus.Right, focus.Top, 1, focus.Bottom), false, shade: true);
            foreach (var mask in masks) Box(mask, true);
            if (dragging != null && tool.SelectedIndex == 1) Box(dragging, true);
            Box(focus, false);
            if (!resetZoom && dragging == null && layer.Zoom > 1)
            {
                double w = (crop.Right - crop.Left) / layer.Zoom, h = (crop.Bottom - crop.Top) / layer.Zoom;
                double x = crop.Left + (crop.Right - crop.Left - w) * layer.Pan[0];
                double y = crop.Top + (crop.Bottom - crop.Top - h) * layer.Pan[1];
                Box(new(x, y, x + w, y + h), false, zoom: true);
            }
        }
        void SetArea(Area area, bool mask)
        {
            if (mask)
            {
                if (masks.Count >= 16) { Notify("Use up to 16 masks per window."); return; }
                masks.Add(area);
            }
            else
            {
                crop = area;
                resetZoom = true;
                edges[0].Value = area.Left * 100;
                edges[1].Value = area.Top * 100;
                edges[2].Value = area.Right * 100;
                edges[3].Value = area.Bottom * 100;
            }
            approved.IsChecked = false;
            Draw();
        }
        overlay.SizeChanged += (_, _) => Draw();
        overlay.PointerPressed += (_, e) =>
        {
            var point = e.GetCurrentPoint(overlay);
            if (size == null || !point.Properties.IsLeftButtonPressed || !Fit().Contains(point.Position)) return;
            if (overlay.CapturePointer(e.Pointer))
            {
                anchor = point.Position;
                e.Handled = true;
            }
        };
        overlay.PointerMoved += (_, e) =>
        {
            var rect = Fit();
            if (anchor is not Point start || rect.Width <= 0 || rect.Height <= 0) return;
            var point = e.GetCurrentPoint(overlay).Position;
            double x = Math.Clamp(point.X, rect.Left, rect.Right), y = Math.Clamp(point.Y, rect.Top, rect.Bottom);
            double UnitX(double px) => Math.Clamp((px - rect.Left) / rect.Width, 0, 1);
            double UnitY(double py) => Math.Clamp((py - rect.Top) / rect.Height, 0, 1);
            dragging = Math.Abs(x - start.X) < 3 || Math.Abs(y - start.Y) < 3 ? null :
                new Area(UnitX(Math.Min(x, start.X)), UnitY(Math.Min(y, start.Y)),
                    UnitX(Math.Max(x, start.X)), UnitY(Math.Max(y, start.Y)));
            Draw();
        };
        overlay.PointerReleased += (_, e) =>
        {
            var area = dragging;
            dragging = null;
            anchor = null;
            overlay.ReleasePointerCapture(e.Pointer);
            if (area != null) SetArea(area, tool.SelectedIndex == 1);
        };
        overlay.PointerCaptureLost += (_, _) => { anchor = null; dragging = null; Draw(); };

        draftFrame = frame =>
        {
            var dimensions = frame.GetProperty("size");
            var next = dimensions.ValueKind == JsonValueKind.Array ? Read<int[]>(dimensions) : null;
            bool changed = size == null || next == null || !size.SequenceEqual(next);
            size = next;
            status.Text = size == null ? frame.GetProperty("status").ToString() :
                $"{size[0]} × {size[1]} · private preview only";
            Display(source, frame.GetProperty("image"));
            if (changed)
            {
                anchor = null;
                dragging = null;
                approved.IsChecked = false;
                approved.IsEnabled = size != null;
                Draw();
            }
        };
        var numeric = new Expander
        {
            Header = "Exact edges", HorizontalAlignment = HorizontalAlignment.Stretch,
            HorizontalContentAlignment = HorizontalAlignment.Stretch,
            Content = Stack(Hint("Enter percentages of the full source, then set a crop or mask."), EdgeFields(edges),
                RustyUi.Toolbar(Command("Set crop from values", () => SetArea(Edges(edges), false)),
                    Command("Mask these values", () => SetArea(Edges(edges), true))))
        };
        var apply = ActionButton("Apply to layout", async () =>
        {
            if (size == null || approved.IsChecked != true)
                throw new InvalidOperationException("Review the current preview and check the confirmation box.");
            await Change(new
            {
                op = "apply", revision = state.Revision, label = label.Text, size, masks, crop,
                zoom = resetZoom ? 1 : layer.Zoom,
                pan = resetZoom ? new[] { 0.5, 0.5 } : layer.Pan
            });
        }, true);
        apply.IsEnabled = false;
        approved.Checked += (_, _) => apply.IsEnabled = size != null;
        approved.Unchecked += (_, _) => apply.IsEnabled = false;
        var tools = RustyUi.Toolbar(tool, Command("Whole window", () => SetArea(new(0, 0, 1, 1), false)), undo, count);
        var editor = Card(Stack(Lines(Heading("Crop & masks · private"), RustyUi.Cell(draft.Title, muted: true)), tools,
            surface, Lines(status, Hint("Drag on the image. Blue outlines the crop, white the zoomed area. Changing the crop resets zoom."))));
        var review = Card(Stack(label, appliedCrop, numeric,
            RustyUi.Inset(Wrap("Black masks apply to every crop of this window in this layout. They stay fixed when content scrolls.")),
            approved, RustyUi.Toolbar(apply, ActionButton("Cancel preview", () => Change(new { op = "cancel", revision = state.Revision })))));
        editor.VerticalAlignment = review.VerticalAlignment = VerticalAlignment.Top;
        presenter.Children.Add(RustyUi.Pair(editor, review, 760, 1.48));
        Draw();
    }
}
