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
        if (output.Mode == "Live") await Output("freeze");
        if (!ReferenceEquals(stage, state) || busy) return;
        choosing = true;
        ready = false;
        UpdateOutput();
        var query = new TextBox { PlaceholderText = "Filter by app or title" };
        pickerSearch = query;
        AutomationProperties.SetName(query, "Filter available app windows");
        var status = Caption("Listing visible, unprotected windows…");
        var list = new ListView { Height = 300, SelectionMode = ListViewSelectionMode.Single };
        AutomationProperties.SetName(list, "Visible windows");
        long picker = 0;
        Source[] sources = [];
        void Filter()
        {
            list.Items.Clear();
            foreach (var source in sources.Where(s =>
                $"{s.App}  {s.Title}".Contains(query.Text.Trim(), StringComparison.OrdinalIgnoreCase)))
                list.Items.Add(new ListViewItem { Tag = source, Content = Stack(Label(source.Title), Caption(source.App)) });
            status.Text = list.Items.Count == 0 ? "No matches. Restore a visible window or clear the filter." :
                $"{list.Items.Count} available · select one window";
        }
        query.TextChanged += (_, _) => Filter();
        async Task Refresh()
        {
            status.Text = "Listing visible, unprotected windows…";
            list.Items.Clear();
            sources = [];
            var result = await CallAsync(new { op = "sources", revision = state.Revision, host = Environment.ProcessId });
            picker = result.GetProperty("picker").GetInt64();
            sources = Read<Source[]>(result.GetProperty("entries"));
            Filter();
        }
        presenter.Children.Clear();
        presenterScroll.ChangeView(null, 0, null, true);
        presenter.Children.Add(Card(Stack(Heading(duplicate ? "Duplicate a region" : index == null ? "Add a source" : "Reconnect a region"),
            Wrap("Only the window you confirm is captured. The private console and reader are excluded. Never select an app mirroring a private window."),
            Row(new FontIcon { Glyph = "\uE721" }, query, ActionButton("Refresh", Refresh)), status, list,
            Line(ActionButton("Private preview…", async () =>
            {
                if ((list.SelectedItem as ListViewItem)?.Tag is not Source source)
                    throw new InvalidOperationException("Select a window first.");
                await StartDraft(state, source.Title, index, source.Index, picker, duplicate);
            }, true), Command("Cancel", () => DrawPresenter(state))))));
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
        var surface = new Grid { Height = 310, Background = new SolidColorBrush(Colors.Black) };
        surface.Children.Add(source);
        surface.Children.Add(overlay);
        var label = new TextBox { Header = "Saved region label", MaxLength = 64, Text = layer.Label };
        var status = Caption("Waiting for the first full window frame…");
        var count = Label("");
        var tool = new ComboBox { ItemsSource = new[] { "Set crop", "Draw mask" }, Width = 144, SelectedIndex = 0 };
        AutomationProperties.SetName(tool, "Drag action");
        var approved = new CheckBox { Content = "I reviewed this window size, crop and all masks" };
        var edges = EdgeBoxes(layer.Crop);
        var masks = layer.Masks.ToList();
        var crop = layer.Crop;
        bool resetZoom = false;
        int[]? size = null;
        Point? anchor = null;
        Area? dragging = null;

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
                Draw();
            }
        };
        var numeric = new Expander
        {
            Header = "Exact edges · percent of source", HorizontalAlignment = HorizontalAlignment.Stretch,
            Content = Stack(Line(edges),
                Line(Command("Set crop from values", () => SetArea(Edges(edges), false)),
                    Command("Mask these values", () => SetArea(Edges(edges), true))))
        };
        presenter.Children.Add(Card(Stack(Heading("Crop & masks · private"), Caption(draft.Title),
            Wrap("Drag on the image. Blue outlines the crop, white the zoomed area. Black masks apply to every crop of this window in this layout. They stay fixed when content scrolls. Changing the crop resets zoom."),
            Line(tool, Command("Whole window", () => SetArea(new(0, 0, 1, 1), false)),
                Command("Undo mask", () =>
                {
                    if (masks.Count == 0) return;
                    masks.RemoveAt(masks.Count - 1);
                    approved.IsChecked = false;
                    Draw();
                }), count),
            surface, status, numeric, label, approved,
            Line(ActionButton("Apply to layout", async () =>
            {
                if (size == null || approved.IsChecked != true)
                    throw new InvalidOperationException("Review the current preview and check the confirmation box.");
                await Change(new
                {
                    op = "apply", revision = state.Revision, label = label.Text, size, masks, crop,
                    zoom = resetZoom ? 1 : layer.Zoom,
                    pan = resetZoom ? new[] { 0.5, 0.5 } : layer.Pan
                });
            }, true), ActionButton("Cancel preview", () => Change(new { op = "cancel", revision = state.Revision }))))));
        Draw();
    }
}
