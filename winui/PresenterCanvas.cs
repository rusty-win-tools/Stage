using Microsoft.UI;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;
using Windows.System;
using Windows.UI.Core;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private bool snapRegions;

    private static bool Pressed(VirtualKey key) =>
        InputKeyboardSource.GetKeyStateForCurrentThread(key).HasFlag(CoreVirtualKeyStates.Down);

    private Task EditSource(StageState state, int index) => state.Connected[index] is string title
        ? StartDraft(state, title, index, null, 0)
        : Choose(index);

    private async Task EditRegion(StageState state, int index, string op)
    {
        if (!ReferenceEquals(stage, state) || busy || choosing || page != 0) return;
        if (op == "duplicate")
        {
            if (state.Connected[index] is string title) await StartDraft(state, title, index, null, 0, true);
            else await Choose(index, true);
            return;
        }
        if (op == "remove")
        {
            if (output.Mode == "Live") await Output("freeze");
            if (!await ConfirmAsync("Remove region?", $"Remove {state.Scene.Layers[index].Label} from this layout?", "Remove")) return;
        }
        int next = op switch
        {
            "earlier" => index - 1,
            "later" => index + 1,
            "front" => state.Scene.Layers.Length - 1,
            "back" => 0,
            _ => index
        };
        await Change(new { op, revision = state.Revision, index }, select: next);
    }

    private Task MoveRegion(StageState state, int index, double dx, double dy, bool resize) =>
        Change(new { op = "drag", revision = state.Revision, index, delta = new[] { dx, dy }, resize, snap = snapRegions },
            select: index);

    private void PresenterShortcuts()
    {
        for (int i = 0; i < 9; i++)
        {
            int index = i;
            AddAccelerator(VirtualKey.Number1 + index, VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift, async () =>
            {
                if (busy || choosing || page == 2 || stage is not { Draft: null } state ||
                    index >= state.Names.Length || index == state.Active) return;
                await GuardAsync(() => Change(new { op = "select", revision = state.Revision, index }, true));
            });
        }
        AddAccelerator(VirtualKey.D, VirtualKeyModifiers.Control, async () =>
        {
            if (stage is { Draft: null, Scene.Layers.Length: > 0 and < 8 } state)
                await GuardAsync(() => EditRegion(state, selected, "duplicate"));
        });
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            if (page == 0 && choosing) pickerSearch?.Focus(FocusState.Keyboard);
        });
        Root.KeyDown += async (_, e) =>
        {
            if (page != 0 || busy || hostDialog || hostCheckingClose || stage is not { } state ||
                Pressed(VirtualKey.Control) || Pressed(VirtualKey.Menu)) return;
            if (e.Key == VirtualKey.Escape && (choosing || state.Draft != null))
            {
                e.Handled = true;
                if (choosing) DrawPresenter(state);
                else await GuardAsync(async () =>
                {
                    if (await ConfirmAsync("Cancel private preview?", "The unapplied crop and masks will be discarded.", "Discard"))
                        await Change(new { op = "cancel", revision = state.Revision });
                });
                return;
            }
            if (choosing || state.Draft != null || state.Scene.Layers.Length == 0 ||
                e.OriginalSource is TextBox or NumberBox or ComboBox or Slider) return;
            int index = selected;
            bool shift = Pressed(VirtualKey.Shift);
            double step = snapRegions ? .05 : .01;
            Func<Task>? run = e.Key switch
            {
                VirtualKey.S => () => EditRegion(state, index, shift ? "include" : "spotlight"),
                VirtualKey.Delete => () => EditRegion(state, index, "remove"),
                VirtualKey.Enter when e.OriginalSource is not Button => () => EditSource(state, index),
                VirtualKey.Left => () => MoveRegion(state, index, -step, 0, shift),
                VirtualKey.Right => () => MoveRegion(state, index, step, 0, shift),
                VirtualKey.Up => () => MoveRegion(state, index, 0, -step, shift),
                VirtualKey.Down => () => MoveRegion(state, index, 0, step, shift),
                _ => null
            };
            if (run == null) return;
            e.Handled = true;
            await GuardAsync(run);
        };
    }

    private Grid RegionCanvas(StageState state, ListView list)
    {
        var background = PreviewSurface(9d / 16);
        preview = new Image { Stretch = Stretch.Uniform };
        AutomationProperties.SetName(preview, "Masked layout preview");
        background.Children.Add(preview);
        var canvas = new Canvas { IsTabStop = true, UseSystemFocusVisuals = true };
        AutomationProperties.SetName(canvas, "Move a region with arrows or resize with Shift and arrows");
        background.Children.Add(canvas);
        var layers = state.Scene.Layers;
        var outlines = new Border?[layers.Length];

        Rect Frame()
        {
            double w = Math.Min(canvas.ActualWidth, canvas.ActualHeight * 16 / 9);
            double h = w * 9 / 16;
            return new Rect((canvas.ActualWidth - w) / 2, (canvas.ActualHeight - h) / 2, w, h);
        }
        void Place(Border box, Area area)
        {
            var frame = Frame();
            Canvas.SetLeft(box, frame.Left + frame.Width * area.Left);
            Canvas.SetTop(box, frame.Top + frame.Height * area.Top);
            box.Width = Math.Max(1, frame.Width * (area.Right - area.Left));
            box.Height = Math.Max(1, frame.Height * (area.Bottom - area.Top));
            box.Clip = new RectangleGeometry { Rect = new Rect(0, 0, box.Width, box.Height) };
        }
        void Highlight()
        {
            for (int i = 0; i < layers.Length; i++)
            {
                if (outlines[i] is not { } box) continue;
                bool chosen = i == list.SelectedIndex;
                box.BorderBrush = new SolidColorBrush(layers[i].Spotlight ? Colors.Gold : chosen ? Colors.DeepSkyBlue : Colors.White);
                box.BorderThickness = new Thickness(chosen ? 3 : 1);
            }
        }
        list.SelectionChanged += (_, _) => Highlight();
        canvas.SizeChanged += (_, _) =>
        {
            for (int i = 0; i < layers.Length; i++)
                if (outlines[i] is { } box) Place(box, layers[i].Place);
        };
        for (int i = 0; i < layers.Length; i++)
        {
            int index = i;
            var layer = layers[index];
            if (!layer.Enabled) continue;
            var chrome = new Grid { IsHitTestVisible = false };
            chrome.Children.Add(new Border
            {
                Background = new SolidColorBrush(Colors.Black), Padding = new(6, 2, 6, 2),
                HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top,
                Child = new TextBlock
                {
                    Text = $"{(layer.Spotlight ? "● " : "")}{index + 1}",
                    Foreground = new SolidColorBrush(layer.Spotlight ? Colors.Gold : Colors.White)
                }
            });
            chrome.Children.Add(new Border
            {
                Background = new SolidColorBrush(Colors.White), Width = 12, Height = 12,
                HorizontalAlignment = HorizontalAlignment.Right, VerticalAlignment = VerticalAlignment.Bottom
            });
            var outline = new Border
            {
                Background = new SolidColorBrush(Colors.Transparent), Child = chrome,
                ContextFlyout = RegionMenu(state, index)
            };
            outlines[index] = outline;
            canvas.Children.Add(outline);
            AutomationProperties.SetName(outline, $"Region {index + 1}: {layer.Label}");
            ToolTipService.SetToolTip(outline, $"{index + 1} · {layer.Label}\nDouble-click to edit crop and masks.");
            Point? origin = null;
            uint pointer = 0;
            bool resize = false;
            outline.PointerPressed += (_, e) =>
            {
                if (origin.HasValue || busy || choosing || !ReferenceEquals(state, stage)) return;
                var point = e.GetCurrentPoint(outline);
                list.SelectedIndex = index;
                canvas.Focus(FocusState.Pointer);
                if (!point.Properties.IsLeftButtonPressed || !outline.CapturePointer(e.Pointer)) return;
                resize = point.Position.X >= outline.ActualWidth - 20 && point.Position.Y >= outline.ActualHeight - 20;
                origin = e.GetCurrentPoint(canvas).Position;
                pointer = e.Pointer.PointerId;
                e.Handled = true;
            };
            outline.PointerMoved += (_, e) =>
            {
                if (origin is not Point start || e.Pointer.PointerId != pointer) return;
                var frame = Frame();
                if (frame.Width <= 0 || frame.Height <= 0) return;
                var point = e.GetCurrentPoint(canvas).Position;
                var area = layer.Place;
                double dx = (point.X - start.X) / frame.Width, dy = (point.Y - start.Y) / frame.Height;
                double Snap(double n) => snapRegions ? Math.Round(n * 20, MidpointRounding.AwayFromZero) / 20 : n;
                double w = area.Right - area.Left, h = area.Bottom - area.Top;
                double x = Math.Clamp(Snap(area.Left + dx), 0, Math.Max(0, 1 - w));
                double y = Math.Clamp(Snap(area.Top + dy), 0, Math.Max(0, 1 - h));
                Place(outline, resize
                    ? area with { Right = Math.Clamp(Snap(area.Right + dx), Math.Min(1, area.Left + .1), 1),
                        Bottom = Math.Clamp(Snap(area.Bottom + dy), Math.Min(1, area.Top + .12), 1) }
                    : new Area(x, y, x + w, y + h));
            };
            outline.PointerReleased += async (_, e) =>
            {
                if (origin is not Point start || e.Pointer.PointerId != pointer) return;
                var end = e.GetCurrentPoint(canvas).Position;
                var frame = Frame();
                origin = null;
                outline.ReleasePointerCapture(e.Pointer);
                Place(outline, layer.Place);
                if (busy || choosing || !ReferenceEquals(stage, state) || frame.Width <= 0 || frame.Height <= 0) return;
                if (Math.Abs(end.X - start.X) + Math.Abs(end.Y - start.Y) >= 3)
                    await GuardAsync(() => MoveRegion(state, index, (end.X - start.X) / frame.Width,
                        (end.Y - start.Y) / frame.Height, resize));
                else if (Pressed(VirtualKey.Shift)) await GuardAsync(() => EditRegion(state, index, "include"));
            };
            void Cancel()
            {
                if (origin == null) return;
                origin = null;
                Place(outline, layer.Place);
            }
            outline.PointerCanceled += (_, _) => Cancel();
            outline.PointerCaptureLost += (_, _) => Cancel();
            outline.DoubleTapped += async (_, _) => await GuardAsync(() => EditSource(state, index));
        }
        return background;
    }
}
