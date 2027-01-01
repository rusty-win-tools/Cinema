using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using System.Text.Json;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private static NumberBox CinemaNumber(string label, double min, double max, double step = 1) => new()
    {
        Header = label, Minimum = min, Maximum = max, SmallChange = step,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact
    };

    private static bool CinemaEditing(DependencyObject? element)
    {
        while (element != null)
        {
            if (element is TextBox or NumberBox or ComboBox or Slider or AutoSuggestBox or ContentDialog) return true;
            element = VisualTreeHelper.GetParent(element);
        }
        return false;
    }

    private (Grid Bar, Action Refresh) CinemaTimeline(Func<Task> checkpoint)
    {
        var time = RustyUi.Cell("", numeric: true, muted: true);
        time.VerticalAlignment = VerticalAlignment.Center;
        var seek = new Slider { Minimum = 0, Maximum = 1, StepFrequency = 100, IsThumbToolTipEnabled = false };
        AutomationProperties.SetName(seek, "Playback position in milliseconds");
        var volume = new Slider { Minimum = 0, Maximum = 100, StepFrequency = 1, Width = 106 };
        AutomationProperties.SetName(volume, "Playback volume");
        var sound = new Button { Content = "Mute", MinWidth = 78 };
        ToolTipService.SetToolTip(sound, "Mute or restore sound (M)");
        var bar = Row(time, seek, RustyUi.Toolbar(sound, volume));
        var pending = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(150) };
        Windows.Media.Playback.MediaPlayer? target = null;
        bool refreshing = false;
        static string Stamp(double ms)
        {
            var span = TimeSpan.FromMilliseconds(Math.Max(ms, 0));
            return $"{(int)span.TotalHours:00}:{span:mm\\:ss}";
        }
        void Refresh()
        {
            var player = cinemaPlayer;
            if (target != player) { pending.Stop(); target = null; }
            bar.Visibility = ShowIf(player != null);
            if (player == null) return;
            var session = player.PlaybackSession;
            var duration = session.NaturalDuration.TotalMilliseconds;
            refreshing = true;
            try
            {
                seek.IsEnabled = session.CanSeek && duration > 0;
                seek.Maximum = Math.Max(1, duration);
                if (!pending.IsEnabled) seek.Value = Math.Clamp(session.Position.TotalMilliseconds, 0, seek.Maximum);
                time.Text = $"{Stamp(seek.Value)} / {Stamp(duration)}";
                volume.Value = Math.Round(player.Volume * 100);
                sound.Content = player.IsMuted ? "Unmute" : "Mute";
            }
            finally { refreshing = false; }
        }
        seek.ValueChanged += (_, _) =>
        {
            if (refreshing || cinemaPlayer == null || cinemaClosed) return;
            target = cinemaPlayer;
            pending.Stop();
            pending.Start();
            time.Text = $"{Stamp(seek.Value)} / {Stamp(seek.Maximum)}";
        };
        pending.Tick += async (_, _) =>
        {
            pending.Stop();
            if (cinemaClosed || target == null || target != cinemaPlayer || !target.PlaybackSession.CanSeek) return;
            await GuardAsync(async () =>
            {
                target.PlaybackSession.Position = TimeSpan.FromMilliseconds(seek.Value);
                await checkpoint();
            });
        };
        Closed += (_, _) => pending.Stop();
        sound.Click += async (_, _) => await GuardAsync(async () =>
        {
            if (cinemaPlayer == null) return;
            cinemaPlayer.IsMuted = !cinemaPlayer.IsMuted;
            Refresh();
            await checkpoint();
        });
        volume.ValueChanged += (_, _) =>
        {
            if (refreshing || cinemaPlayer == null || cinemaClosed) return;
            cinemaPlayer.IsMuted = false;
            cinemaPlayer.Volume = volume.Value / 100;
        };
        Refresh();
        return (bar, Refresh);
    }

    private Action<AppWindowPresenterKind> CinemaPresentation(Grid page, Grid surface, Border overlay)
    {
        var exit = new Button { Content = "Return  ·  Esc" };
        exit.HorizontalAlignment = HorizontalAlignment.Right;
        exit.VerticalAlignment = VerticalAlignment.Top;
        exit.Margin = new Thickness(12);
        exit.Visibility = Visibility.Collapsed;
        surface.Children.Add(exit);
        var normal = AppWindow.Presenter;
        var idle = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
        exit.Click += async (_, _) => await GuardAsync(() =>
        {
            Switch(AppWindowPresenterKind.Default);
            return Task.CompletedTask;
        });
        void Reveal()
        {
            if (surface.Parent != Root) return;
            exit.Visibility = Visibility.Visible;
            idle.Stop();
            idle.Start();
        }
        idle.Tick += (_, _) =>
        {
            idle.Stop();
            if (cinemaPlayer?.PlaybackSession.PlaybackState == Windows.Media.Playback.MediaPlaybackState.Playing)
                exit.Visibility = Visibility.Collapsed;
        };
        surface.PointerMoved += (_, _) => Reveal();
        surface.PointerPressed += (_, _) => Reveal();
        void Restore()
        {
            if (surface.Parent != Root) return;
            idle.Stop();
            exit.Visibility = Visibility.Collapsed;
            Root.Children.Remove(surface);
            Grid.SetRowSpan(surface, 1);
            page.Children.Add(surface);
            Navigation.Visibility = Visibility.Visible;
            ExtendsContentIntoTitleBar = true;
            SetTitleBar(TitleDrag);
            GoTo(0);
        }
        void Switch(AppWindowPresenterKind requested)
        {
            if (surface.Parent == Root)
            {
                bool leave = requested == AppWindow.Presenter.Kind;
                AppWindow.SetPresenter(normal);
                Restore();
                if (leave) return;
            }
            if (requested == AppWindowPresenterKind.Default) return;
            if (cinemaPlayer == null) throw new InvalidOperationException("Play a local file first.");
            GoTo(0);
            SetTitleBar(null);
            ExtendsContentIntoTitleBar = false;
            Navigation.Visibility = Visibility.Collapsed;
            page.Children.Remove(surface);
            Grid.SetRowSpan(surface, Root.RowDefinitions.Count);
            Root.Children.Add(surface);
            try
            {
                AppWindow.SetPresenter(requested);
                Reveal();
            }
            catch
            {
                Restore();
                throw;
            }
        }
        AppWindow.Changed += (_, change) =>
        {
            if (!cinemaClosed && change.DidPresenterChange && AppWindow.Presenter.Kind == AppWindowPresenterKind.Overlapped)
                Restore();
        };
        surface.DoubleTapped += async (_, args) =>
        {
            if (args.OriginalSource is DependencyObject element && CinemaEditing(element)) return;
            args.Handled = true;
            await GuardAsync(() => { Switch(AppWindowPresenterKind.FullScreen); return Task.CompletedTask; });
        };
        surface.SizeChanged += (_, _) =>
        {
            if (overlay.Tag is double fraction)
                overlay.Margin = new Thickness(12, 0, 12, surface.ActualHeight * fraction);
        };
        Closed += (_, _) => idle.Stop();
        return Switch;
    }

    private sealed record CinemaCue(long Start, long End, string Text);

    private (FrameworkElement Page, Func<Task> Open, Func<bool> Dirty, Func<bool> Busy) CaptionWorkshop()
    {
        var empty = RustyUi.Empty("\uE70F", "No track loaded",
            "Choose a track under Subtitles and select Load selected track to edit a copy.");
        var instructions = CinemaNote("");
        instructions.IsTextSelectionEnabled = true;
        var item = CinemaNumber("Cue number", 1, 1);
        var from = CinemaNumber("Start (ms)", 0, 3_599_999_999, 100);
        var to = CinemaNumber("End (ms)", 0, 3_599_999_999, 100);
        var text = new TextBox
        {
            Header = "Cue text", AcceptsReturn = true, TextWrapping = TextWrapping.Wrap,
            MaxLength = 16384, MinHeight = 118, MaxHeight = 260
        };
        var filename = new TextBox { Header = "New SRT name", MaxLength = 240 };
        var detail = new StackPanel { Spacing = 10, Visibility = Visibility.Collapsed };
        var state = CinemaNote("");
        var positionLabel = Heading("");
        CinemaCue[] rows = [];
        int selected = 0, delay = 0;
        bool loading = false, dirty = false, busy = false;
        void MarkDirty()
        {
            if (loading || rows.Length == 0) return;
            dirty = true;
            state.Text = "Unsaved changes · original track and playback are unchanged.";
        }
        from.ValueChanged += (_, _) => MarkDirty();
        to.ValueChanged += (_, _) => MarkDirty();
        text.TextChanging += (_, _) => MarkDirty();
        void Commit()
        {
            if (!double.IsFinite(from.Value) || !double.IsFinite(to.Value) || from.Value >= to.Value)
                throw new InvalidOperationException("Set an end time after the start.");
            string body = text.Text.ReplaceLineEndings("\n").Trim();
            if (body.Split('\n').Any(string.IsNullOrWhiteSpace) || System.Text.Encoding.UTF8.GetByteCount(body) > 16 * 1024)
                throw new InvalidOperationException("Check blank lines or cue text longer than 16 KiB.");
            rows[selected] = new CinemaCue((long)from.Value, (long)to.Value, body);
        }
        void Select(int target)
        {
            loading = true;
            selected = Math.Clamp(target, 0, rows.Length - 1);
            positionLabel.Text = $"Cue {selected + 1:N0} of {rows.Length:N0}";
            item.Value = selected + 1;
            from.Value = rows[selected].Start;
            to.Value = rows[selected].End;
            text.Text = rows[selected].Text;
            loading = false;
        }
        Task Step(int offset)
        {
            Commit();
            Select(selected + offset);
            return Task.CompletedTask;
        }
        item.ValueChanged += async (_, _) =>
        {
            if (loading || rows.Length == 0) return;
            await GuardAsync(() =>
            {
                try
                {
                    Commit();
                    Select((int)item.Value - 1);
                }
                finally
                {
                    loading = true;
                    item.Value = selected + 1;
                    loading = false;
                }
                return Task.CompletedTask;
            });
        };
        async Task OpenAsync()
        {
            if (busy || dirty && !await ConfirmAsync("Replace the caption draft?", "Unsaved corrections in Edit & export will be lost.", "Replace")) return;
            busy = true;
            try
            {
                var draft = await CallAsync(new { op = "draft" });
                var next = draft.GetProperty("rows").Deserialize<CinemaCue[]>() ?? [];
                if (next.Length == 0) throw new InvalidOperationException("This track has no readable cues.");
                cinemaPlayer?.Pause();
                var source = draft.GetProperty("source").GetString();
                delay = draft.GetProperty("delay").GetInt32();
                loading = true;
                rows = next;
                item.Maximum = next.Length;
                filename.Text = $"{Path.GetFileNameWithoutExtension(source)} - corrected.srt";
                var position = (cinemaPlayer?.PlaybackSession.Position.TotalMilliseconds ?? 0) - delay;
                int index = Array.FindIndex(rows, cue => cue.End > position);
                Select(index < 0 ? rows.Length - 1 : index);
                dirty = false;
                instructions.Text = $"{source}\n{rows.Length} cues · {draft.GetProperty("skipped")} invalid blocks skipped. Export applies {delay:+#;-#;0} ms to these original times.";
                state.Text = "Edits affect only the exported copy.";
                detail.Visibility = Visibility.Visible;
                empty.Visibility = Visibility.Collapsed;
                GoTo(4);
            }
            finally { loading = busy = false; }
        }
        var page = new ScrollViewer { Content = new StackPanel { Children = { empty, detail } } };
        var save = ActionButton("Save new SRT", async () =>
        {
            if (busy || rows.Length == 0) return;
            Commit();
            busy = true;
            page.IsEnabled = false;
            try
            {
                if (await OpenFolderAsync() is not string folder) return;
                var saved = await CallAsync(new { op = "export_draft", rows, delay, folder, name = filename.Text });
                state.Text = $"Saved {saved.GetProperty("path")}";
                dirty = false;
            }
            finally { busy = false; page.IsEnabled = true; }
        }, true);
        var edit = Card(new StackPanel { Spacing = 10, Children =
        {
            RustyUi.Toolbar(positionLabel, ActionButton("Previous", () => Step(-1)), ActionButton("Next", () => Step(1))),
            RustyUi.Tiles(new FrameworkElement[] { item, from, to }, 142, 3), text
        } });
        var export = Card(new StackPanel { Spacing = 10, Children =
        {
            Heading("Export copy"), instructions, filename, save, state
        } });
        detail.Children.Add(RustyUi.Pair(edit, export, 745, 1.5));
        AutomationProperties.SetName(page, "Correct a copy of the selected subtitle track");
        return (page, OpenAsync, () => dirty, () => busy);
    }
}
