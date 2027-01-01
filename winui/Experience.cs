using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using System.Text.Json;
using Windows.ApplicationModel.DataTransfer;
using Windows.Media.Core;
using Windows.Media.Playback;
using Windows.Storage;
using Windows.Storage.Pickers;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private sealed record CinemaQueueItem(int Index, string Path, long Position, long Duration);
    private sealed record CinemaPlaylist(string Name, int Count);

    private static string CinemaTime(long ms)
    {
        var span = TimeSpan.FromMilliseconds(ms);
        return $"{(int)span.TotalHours:00}:{span:mm\\:ss}";
    }

    private static CinemaQueueItem MediaEntry(int index, string path, JsonElement detail) =>
        new(index, path, detail.GetProperty("position").GetInt64(), detail.GetProperty("duration").GetInt64());

    private static Grid PlaybackRow(CinemaQueueItem? item, bool history = false)
    {
        var name = item == null ? "Media" : (history ? "" : $"{item.Index + 1:00}   ") + Path.GetFileName(item.Path);
        string resume = item == null ? "Resume" : item.Position > 0 ? CinemaTime(item.Position) : "–";
        string length = item == null ? "Duration" : item.Duration > 0 ? CinemaTime(item.Duration) : "–";
        var line = RustyUi.Cells((RustyUi.Cell(name, muted: item == null), 2.35),
            (RustyUi.Cell(resume, true, item == null), 1.1), (RustyUi.Cell(length, true, item == null), 1.1));
        if (item != null)
        {
            ToolTipService.SetToolTip(line, item.Path);
            AutomationProperties.SetName(line, $"{item.Path}, resume {resume}, duration {length}");
        }
        return line;
    }

    private sealed record CaptionCue(long Start, long End, string Text);

    private static Grid CueLine(CaptionCue? cue)
    {
        var stamp = cue == null ? "Start" : $"{CinemaTime(cue.Start)}.{cue.Start % 1000:000}";
        var body = RustyUi.Cell(cue?.Text ?? "Caption", muted: cue == null);
        body.TextWrapping = TextWrapping.Wrap;
        body.MaxLines = 3;
        if (cue != null) ToolTipService.SetToolTip(body, cue.Text);
        return RustyUi.Cells((RustyUi.Cell(stamp, true, cue == null), 1), (body, 2.1));
    }

    private readonly DispatcherTimer playbackTimer = new() { Interval = TimeSpan.FromMilliseconds(100) };
    private MediaPlayer? cinemaPlayer;
    private MediaSource? cinemaSource;
    private string? cinemaPath;
    private bool cinemaClosed;

    partial void OnPreviewClosed()
    {
        cinemaClosed = true;
        playbackTimer.Stop();
        ReleasePlayback();
    }

    private void ReleasePlayback()
    {
        cinemaPath = null;
        if (cinemaPlayer is not null)
        {
            cinemaPlayer.Pause();
            cinemaPlayer.Source = null;
            cinemaPlayer.Dispose();
            cinemaPlayer = null;
        }
        cinemaSource?.Dispose();
        cinemaSource = null;
    }

    private static TextBlock CinemaNote(string text)
    {
        var note = Caption(text);
        note.TextWrapping = TextWrapping.Wrap;
        note.TextTrimming = TextTrimming.None;
        return note;
    }

    private static ListView MediaList<T>(string name, Func<T, FrameworkElement> draw, Grid? headings = null)
    {
        var list = new ListView { SelectionMode = ListViewSelectionMode.Single, ItemContainerStyle = StyleFor("ResultItem") };
        AutomationProperties.SetName(list, name);
        if (headings != null)
        {
            var header = RustyUi.Inset(headings);
            header.Padding = new Thickness(12, 5, 14, 5);
            list.Header = header;
        }
        // Build cells only for realized rows; selections and cue jumps retain the original data objects.
        list.ContainerContentChanging += (_, args) =>
        {
            if (args.InRecycleQueue || args.Item is not T entry) return;
            args.ItemContainer.Content = draw(entry);
            args.Handled = true;
        };
        return list;
    }

    private static ScrollViewer CinemaWorkspace(FrameworkElement main, FrameworkElement side,
        double breakpoint = 800, double weight = 1)
    {
        main.VerticalAlignment = side.VerticalAlignment = VerticalAlignment.Top;
        var panels = RustyUi.Pair(main, side, breakpoint, weight);
        panels.Padding = new Thickness(0, 0, 6, 2);
        return new ScrollViewer { Content = panels, HorizontalScrollMode = ScrollMode.Disabled };
    }

    private void BuildPages()
    {
        var screen = new MediaPlayerElement { AreTransportControlsEnabled = true, AutoPlay = false };
        AutomationProperties.SetName(screen, "Local media playback");
        screen.TransportControls = new MediaTransportControls();
        var title = Heading("No media selected");
        title.TextTrimming = TextTrimming.CharacterEllipsis;
        var description = Caption("Open a video or audio file, or start a saved playlist.");
        var welcome = new Border
        {
            VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Center
        };
        var subtitles = new TextBlock
        {
            TextWrapping = TextWrapping.Wrap, FontSize = 24, MaxLines = 4, TextAlignment = TextAlignment.Center,
            Foreground = new SolidColorBrush(Microsoft.UI.Colors.White)
        };
        var overlay = new Border
        {
            Background = new SolidColorBrush(Windows.UI.Color.FromArgb(190, 0, 0, 0)), Child = subtitles,
            Padding = new Thickness(10, 4, 10, 4), Margin = new Thickness(12, 0, 12, 86),
            HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Bottom,
            IsHitTestVisible = false, Visibility = Visibility.Collapsed
        };
        var surface = new Grid
        {
            CornerRadius = new CornerRadius(10),
            Children = { screen, welcome, overlay }
        };
        void Welcome(string? action = null)
        {
            screen.Visibility = Visibility.Collapsed;
            overlay.Visibility = Visibility.Collapsed;
            surface.Background = null;
            welcome.Child = action == null
                ? RustyUi.Empty("\uE714", "Drop media here", "Open local video or audio (Ctrl+O), or play a saved playlist from Library.")
                : RustyUi.Empty("\uE768", action, "Press Space or choose Play on the playback bar.");
            welcome.Visibility = Visibility.Visible;
        }
        Welcome();
        var playingPage = new Grid { Children = { surface } };
        var present = CinemaPresentation(playingPage, surface, overlay);
        var editor = CaptionWorkshop();
        var queue = MediaList<CinemaQueueItem>("Queued media", item => PlaybackRow(item), PlaybackRow(null));
        queue.MaxHeight = 360;
        var queueBody = new Grid();
        var queueEmpty = RustyUi.Empty("\uE8FD", "No media in the queue", "Drop files here or choose Add files (Ctrl+Shift+O).");
        var noMatches = RustyUi.Empty("\uE721", "No matching files", "Edit the filter to see more of the queue.");
        var queueFilter = new TextBox { PlaceholderText = "Filter files   ·   Ctrl+F" };
        AutomationProperties.SetName(queueFilter, "Filter the play queue");
        var queueInfo = CinemaNote("");
        var queuePath = new TextBlock { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        var libraryWarning = Caption("Library unreadable. Queue, playlists, history and settings are for this session only.");
        libraryWarning.Visibility = Visibility.Collapsed;
        libraryWarning.TextWrapping = TextWrapping.Wrap;
        var libraryLocation = Caption("");
        libraryLocation.TextWrapping = TextWrapping.Wrap;
        libraryLocation.IsTextSelectionEnabled = true;
        var repeat = new ComboBox { ItemsSource = new[] { "Repeat off", "Repeat all", "Repeat one" }, SelectedIndex = 0 };
        AutomationProperties.SetName(repeat, "Repeat mode");
        double[] rates = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
        var speed = new ComboBox { ItemsSource = rates.Select(n => $"{n}×").ToArray(), SelectedIndex = 2 };
        AutomationProperties.SetName(speed, "Playback speed");
        var remember = new CheckBox { Content = new TextBlock { Text = "Resume manually opened media from saved positions", TextWrapping = TextWrapping.Wrap } };
        var pair = new CheckBox { Content = new TextBlock { Text = "Find matching subtitles beside media when playback opens", TextWrapping = TextWrapping.Wrap } };
        var skip = CinemaNumber("Skip (seconds)", 1, 60);
        var fontSize = CinemaNumber("Text size", 14, 52);
        var opacity = CinemaNumber("Background (%)", 0, 100);
        var lift = CinemaNumber("Bottom margin (%)", 0, 60);
        var bold = new CheckBox { Content = "Bold" };
        var color = new ColorPicker { IsAlphaEnabled = false, IsColorSpectrumVisible = true };
        AutomationProperties.SetName(color, "Caption color");
        var styleSample = new TextBlock { Text = "A line of dialogue", TextWrapping = TextWrapping.Wrap };
        var styleBackground = new Border { Child = styleSample, Padding = new Thickness(8) };
        var outputName = new TextBox { Header = "New SRT name", MaxLength = 240 };
        var showCaptions = new CheckBox { Content = "Captions", IsChecked = true };
        var playlists = MediaList<CinemaPlaylist>("Saved playlists", playlist =>
            RustyUi.Cells((RustyUi.Cell(playlist.Name), 3), (RustyUi.Cell($"{playlist.Count:N0}", true), 1)),
            RustyUi.Cells((RustyUi.Cell("Playlist", muted: true), 3), (RustyUi.Cell("Files", true, true), 1)));
        playlists.MaxHeight = 230;
        var listsEmpty = RustyUi.Empty("\uE8FD", "No playlists", "Save the play queue with a name to reuse it here.");
        var playlistTools = new StackPanel { Spacing = 10, Visibility = Visibility.Collapsed };
        var listFiles = MediaList<string>("Files in this playlist", CinemaNote);
        listFiles.MaxHeight = 220;
        var rename = new TextBox { Header = "Playlist name", MaxLength = 128 };
        var playlistName = new TextBox { PlaceholderText = "New playlist name", MaxLength = 128 };
        AutomationProperties.SetName(playlistName, "New playlist name");
        var recent = MediaList<CinemaQueueItem>("Playback history", item =>
            new StackPanel { Spacing = 3, Margin = new Thickness(0, 5, 0, 5), Children =
            {
                PlaybackRow(item, true), CinemaNote(item.Path)
            } }, PlaybackRow(null));
        recent.MaxHeight = 360;
        var recentEmpty = RustyUi.Empty("\uE81C", "No recent media", "Play a file to see its history and saved position here.");
        var recentActions = RustyUi.Toolbar();
        var trackChoice = new ComboBox { Header = "Attached subtitle tracks", HorizontalAlignment = HorizontalAlignment.Stretch };
        var delay = new NumberBox
        {
            Header = "Delay in ms (+ later)", Value = 0, Minimum = -600000, Maximum = 600000,
            SmallChange = 100, SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact
        };
        var trackStatus = Caption("Attach an SRT or VTT file to the current item.");
        trackStatus.TextWrapping = TextWrapping.Wrap;
        var search = new TextBox { PlaceholderText = "Find caption text" };
        AutomationProperties.SetName(search, "Search subtitle cues");
        var cues = MediaList<CaptionCue>("Select a caption and jump to it", CueLine, CueLine(null));
        var noCues = RustyUi.Empty("\uE7F0", "No captions to show", "Attach an SRT or VTT file to browse its cues.");
        var cuesNotFound = CinemaNote("No matching captions. Try a shorter phrase.");
        foreach (var state in new[] { noMatches, listsEmpty, recentEmpty, noCues }) state.Style = StyleFor("Inset");
        cues.IsItemClickEnabled = true;
        cues.MaxHeight = 364;
        string[] sources = [];
        CinemaQueueItem[] queueItems = [];
        CaptionCue[] timeline = [];
        long[] latestEnd = [];
        int clockTicks = 0;
        bool busy = false, initialized = false, rendering = false, readOnly = false;
        string? current = null, trackKey = null;
        long resumePoint = 0;
        int skipSeconds = 10;
        double initialVolume = 0.7;
        bool initialMuted = false;
        int? activePlaylist = null;
        var skipBack = new Button { Content = "Back" };
        var skipForward = new Button { Content = "Forward" };

        int QueueIndex() => queue.SelectedItem is CinemaQueueItem selected ? selected.Index : -1;
        void FilterQueue(int selected)
        {
            var words = queueFilter.Text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
            var visible = words.Length == 0 ? queueItems : queueItems.Where(item =>
                words.All(word => Path.GetFileName(sources[item.Index]).Contains(word, StringComparison.CurrentCultureIgnoreCase))).ToArray();
            queue.ItemsSource = visible;
            queue.SelectedIndex = Array.FindIndex(visible, row => row.Index == selected);
            queue.Visibility = queueInfo.Visibility = ShowIf(visible.Length > 0);
            queueBody.Visibility = ShowIf(sources.Length > 0);
            queueEmpty.Visibility = ShowIf(sources.Length == 0);
            noMatches.Visibility = ShowIf(sources.Length > 0 && visible.Length == 0);
            queueInfo.Text = $"{visible.Length} of {sources.Length} queued" +
                (current == null ? "" : $" · Current: {Path.GetFileName(current)}");
        }
        queueFilter.TextChanged += (_, _) =>
        {
            int index = QueueIndex();
            FilterQueue(index < 0 ? Array.IndexOf(sources, current) : index);
        };
        void LoadRecent(JsonElement state)
        {
            var details = state.GetProperty("recentDetails");
            var history = state.GetProperty("recent").EnumerateArray()
                .Select((entry, i) => MediaEntry(i, entry.GetString() ?? "", details[i])).ToArray();
            recent.ItemsSource = history;
            recent.Visibility = recentActions.Visibility = ShowIf(history.Length > 0);
            recentEmpty.Visibility = ShowIf(history.Length == 0);
        }

        object Sound() => new
        {
            volume = cinemaPlayer?.Volume ?? initialVolume,
            muted = cinemaPlayer?.IsMuted ?? initialMuted,
            rate = rates[Math.Max(0, speed.SelectedIndex)]
        };
        void Style(TextBlock text, Border background)
        {
            if (!double.IsFinite(fontSize.Value) || !double.IsFinite(opacity.Value)) return;
            text.FontSize = fontSize.Value;
            text.FontWeight = bold.IsChecked == true ? Microsoft.UI.Text.FontWeights.Bold : Microsoft.UI.Text.FontWeights.Normal;
            text.Foreground = new SolidColorBrush(color.Color);
            background.Background = new SolidColorBrush(Windows.UI.Color.FromArgb((byte)Math.Round(opacity.Value * 2.55), 0, 0, 0));
        }
        void LoadSettings(JsonElement settings, bool resetControls)
        {
            var sound = settings.GetProperty("sound");
            initialVolume = sound.GetProperty("volume").GetDouble();
            initialMuted = sound.GetProperty("muted").GetBoolean();
            showCaptions.IsChecked = settings.GetProperty("captions").GetBoolean();
            if (!resetControls) return;
            speed.SelectedIndex = Math.Max(0, Array.IndexOf(rates, sound.GetProperty("rate").GetDouble()));
            remember.IsChecked = settings.GetProperty("remember").GetBoolean();
            pair.IsChecked = settings.GetProperty("auto_pair").GetBoolean();
            skip.Value = skipSeconds = settings.GetProperty("skip_seconds").GetInt32();
            skipBack.Content = $"−{skipSeconds} s";
            skipForward.Content = $"+{skipSeconds} s";
            var style = settings.GetProperty("appearance");
            var rgb = style.GetProperty("color");
            color.Color = Windows.UI.Color.FromArgb(255, rgb[0].GetByte(), rgb[1].GetByte(), rgb[2].GetByte());
            fontSize.Value = style.GetProperty("size").GetDouble();
            opacity.Value = style.GetProperty("opacity").GetDouble();
            lift.Value = style.GetProperty("lift").GetDouble();
            bold.IsChecked = style.GetProperty("bold").GetBoolean();
            Style(subtitles, overlay);
            Style(styleSample, styleBackground);
            overlay.Tag = lift.Value / 100;
            overlay.Margin = new Thickness(12, 0, 12, surface.ActualHeight * lift.Value / 100);
        }
        color.ColorChanged += (_, _) => Style(styleSample, styleBackground);
        fontSize.ValueChanged += (_, _) => Style(styleSample, styleBackground);
        opacity.ValueChanged += (_, _) => Style(styleSample, styleBackground);
        bold.Click += (_, _) => Style(styleSample, styleBackground);

        void FilterCues()
        {
            var query = search.Text.Trim();
            var matches = query.Length == 0 ? timeline : timeline.Where(c =>
                c.Text.Contains(query, StringComparison.CurrentCultureIgnoreCase)).ToArray();
            cues.ItemsSource = matches;
            cues.Visibility = ShowIf(matches.Length > 0);
            noCues.Visibility = ShowIf(timeline.Length == 0);
            cuesNotFound.Visibility = ShowIf(timeline.Length > 0 && matches.Length == 0);
        }
        search.TextChanged += (_, _) => FilterCues();

        void DrawCaptions()
        {
            if (!showCaptions.IsChecked.GetValueOrDefault() || cinemaPlayer == null || timeline.Length == 0)
            {
                overlay.Visibility = Visibility.Collapsed;
                return;
            }
            var now = (long)cinemaPlayer.PlaybackSession.Position.TotalMilliseconds;
            int lo = 0, hi = timeline.Length;
            while (lo < hi)
            {
                var mid = (lo + hi) / 2;
                if (latestEnd[mid] <= now) lo = mid + 1; else hi = mid;
            }
            var visible = new List<string>(4);
            for (int i = lo; i < timeline.Length && timeline[i].Start <= now && visible.Count < 4; i++)
                if (timeline[i].End > now) visible.Add(timeline[i].Text);
            var text = string.Join("\n", visible);
            if (subtitles.Text != text) subtitles.Text = text;
            overlay.Visibility = text.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        }

        async Task CheckpointAsync()
        {
            if (cinemaPlayer == null || cinemaPath == null || cinemaClosed) return;
            var session = cinemaPlayer.PlaybackSession;
            var duration = (long)session.NaturalDuration.TotalMilliseconds;
            var position = (long)session.Position.TotalMilliseconds;
            if (duration > 0 && position >= 0 && position <= duration)
                await CallAsync(new { op = "checkpoint", path = cinemaPath, position, duration, sound = Sound() });
        }
        var timelineBar = CinemaTimeline(CheckpointAsync);
        var toggle = new Button { Content = "Play", Style = StyleFor("AccentButtonStyle"), MinWidth = 72 };
        toggle.Click += async (_, _) => await GuardAsync(ToggleAsync);
        ToolTipService.SetToolTip(toggle, "Play or pause (Space)");
        skipBack.Click += async (_, _) => await GuardAsync(() => SeekAsync(-skipSeconds));
        skipForward.Click += async (_, _) => await GuardAsync(() => SeekAsync(skipSeconds));
        CanClosePreviewAsync = async () =>
        {
            if (busy || editor.Busy()) return false;
            if (editor.Dirty() && !await ConfirmAsync("Discard caption corrections?",
                "Save a new SRT on Edit & export to keep them. Original subtitles are unchanged.", "Discard")) return false;
            await CheckpointAsync();
            return true;
        };
        playbackTimer.Tick += async (_, _) =>
        {
            timelineBar.Refresh();
            DrawCaptions();
            string command = cinemaPlayer?.PlaybackSession.PlaybackState == MediaPlaybackState.Playing ? "Pause" : "Play";
            if (!Equals(toggle.Content, command)) toggle.Content = command;
            if (++clockTicks % 50 == 0 && !busy && cinemaPlayer?.PlaybackSession.PlaybackState == MediaPlaybackState.Playing)
                await GuardAsync(CheckpointAsync);
        };

        async Task StartAsync(string path, long resume, bool autoplay = true)
        {
            var file = await StorageFile.GetFileFromPathAsync(path);
            if (cinemaClosed) return;
            ReleasePlayback();
            welcome.Visibility = Visibility.Collapsed;
            surface.Background = new SolidColorBrush(Microsoft.UI.Colors.Black);
            screen.Visibility = Visibility.Visible;
            description.Text = "Opening media…";
            var player = new MediaPlayer { AutoPlay = false, Volume = initialVolume, IsMuted = initialMuted };
            cinemaPlayer = player;
            cinemaPath = path;
            screen.SetMediaPlayer(player);
            player.MediaOpened += (_, _) => DispatcherQueue.TryEnqueue(async () => await GuardAsync(async () =>
            {
                if (cinemaClosed || player != cinemaPlayer) return;
                var session = player.PlaybackSession;
                session.PlaybackRate = rates[Math.Max(0, speed.SelectedIndex)];
                if (session.CanSeek && resume > 0 && session.NaturalDuration.TotalMilliseconds > 0)
                    session.Position = TimeSpan.FromMilliseconds(Math.Min(resume, Math.Max(0, session.NaturalDuration.TotalMilliseconds - 1)));
                description.Text = (session.NaturalVideoWidth == 0 ? "Audio" :
                    $"{session.NaturalVideoWidth} × {session.NaturalVideoHeight}") + $"   ·   {path}";
                playbackTimer.Start();
                if (autoplay) player.Play();
                else player.Pause();
                var history = await CallAsync(new { op = "opened", path });
                if (cinemaClosed || player != cinemaPlayer) return;
                LoadRecent(history);
                await CheckpointAsync();
            }));
            player.MediaFailed += (_, args) =>
            {
                var message = args.ErrorMessage;
                DispatcherQueue.TryEnqueue(() =>
                {
                    if (cinemaClosed || player != cinemaPlayer) return;
                    description.Text = "Check Windows codecs or try H.264 MP4 or PCM WAV.";
                    present(AppWindowPresenterKind.Default);
                    playbackTimer.Stop();
                    ReleasePlayback();
                    toggle.Content = "Play";
                    Welcome("Playback unavailable");
                    timelineBar.Refresh();
                    Notify($"Cannot play this media. {message}", InfoBarSeverity.Error);
                });
            };
            player.MediaEnded += (_, _) => DispatcherQueue.TryEnqueue(async () =>
            {
                if (cinemaClosed || player != cinemaPlayer) return;
                await GuardAsync(() => ChangeAsync(new { op = "ended", path }, savePosition: false));
            });
            player.PlaybackSession.PlaybackStateChanged += (_, _) => DispatcherQueue.TryEnqueue(async () =>
            {
                if (cinemaClosed || busy || player != cinemaPlayer) return;
                if (player.PlaybackSession.PlaybackState == MediaPlaybackState.Paused)
                    await GuardAsync(CheckpointAsync);
            });
            cinemaSource = MediaSource.CreateFromStorageFile(file);
            player.Source = cinemaSource;
        }

        async Task LoadCaptionsAsync()
        {
            timeline = [];
            latestEnd = [];
            FilterCues();
            DrawCaptions();
            if (trackChoice.SelectedIndex < 0)
            {
                trackStatus.Text = "Attach an SRT or VTT file, or find matching tracks beside the selected media.";
                return;
            }
            trackStatus.Text = "Reading caption track…";
            try
            {
                var info = await CallAsync(new { op = "cues" });
                timeline = info.GetProperty("cues").Deserialize<CaptionCue[]>() ?? [];
                long end = 0;
                latestEnd = timeline.Select(cue => end = Math.Max(end, cue.End)).ToArray();
                trackStatus.Text = $"{timeline.Length} visible cues · {info.GetProperty("skipped")} invalid blocks skipped." +
                    (current == null ? " Open matching media to pair these session-only tracks." : "");
                FilterCues();
                DrawCaptions();
            }
            catch (Exception ex)
            {
                trackStatus.Text = ex.Message;
                Notify(ex.Message, InfoBarSeverity.Warning);
            }
        }

        async Task ChangeAsync(object request, bool savePosition = true, bool settingsChanged = false,
            long? seek = null, bool autoplay = true)
        {
            if (busy || cinemaClosed) return;
            busy = true;
            try
            {
                if (savePosition) await CheckpointAsync();
                var state = await CallAsync(request);
                if (cinemaClosed) return;
                rendering = true;
                readOnly = state.GetProperty("readOnly").GetBoolean();
                libraryWarning.Visibility = ShowIf(readOnly);
                libraryLocation.Text = state.GetProperty("libraryPath").GetString() + (readOnly ?
                    "\nThe existing library was not changed. Close Cinema, move this file aside and reopen to use a fresh library." :
                    "\nThis local file stores paths, playlists, subtitle links and playback settings, not media or caption text.");
                current = state.GetProperty("current").GetString();
                resumePoint = state.GetProperty("resume").GetInt64();
                int oldCount = sources.Length;
                sources = state.GetProperty("queue").Deserialize<string[]>() ?? [];
                var details = state.GetProperty("queueDetails");
                queueItems = sources.Select((path, i) => MediaEntry(i, path, details[i])).ToArray();
                if (oldCount < sources.Length) queueFilter.Text = "";
                FilterQueue(current == null ? -1 : state.GetProperty("selected").GetInt32());
                title.Text = current == null ? "No media selected" : Path.GetFileName(current);
                ToolTipService.SetToolTip(title, current);
                ToolTipService.SetToolTip(description, current);
                repeat.SelectedIndex = state.GetProperty("repeat").GetString() switch { "All" => 1, "One" => 2, _ => 0 };
                LoadSettings(state.GetProperty("settings"), !initialized || settingsChanged);
                activePlaylist = null;
                playlistTools.Visibility = Visibility.Collapsed;
                listFiles.ItemsSource = null;
                var names = state.GetProperty("lists").EnumerateArray()
                    .Select(list => new CinemaPlaylist(list.GetProperty("name").ToString(), list.GetProperty("count").GetInt32())).ToArray();
                playlists.ItemsSource = names;
                playlists.Visibility = ShowIf(names.Length > 0);
                listsEmpty.Visibility = ShowIf(names.Length == 0);
                rename.Text = "";
                LoadRecent(state);
                var tracks = state.GetProperty("tracks");
                var linked = tracks.GetProperty("files").EnumerateArray().ToArray();
                trackChoice.ItemsSource = linked.Select(track => Path.GetFileName(track.GetProperty("path").GetString())).ToArray();
                trackChoice.SelectedIndex = linked.Length == 0 ? -1 : tracks.GetProperty("selected").GetInt32();
                delay.Value = linked.Length == 0 ? 0 : linked[trackChoice.SelectedIndex].GetProperty("delay").GetInt32();
                rendering = false;
                initialized = true;
                if (cinemaPath != current || current == null)
                {
                    playbackTimer.Stop();
                    ReleasePlayback();
                    timelineBar.Refresh();
                    description.Text = current ?? "Choose a video, soundtrack or saved playlist.";
                    toggle.Content = "Play";
                    Welcome(current == null ? null : resumePoint > 0 ? $"Resume at {CinemaTime(resumePoint)}" : "Ready to play");
                }
                bool play = state.GetProperty("play").GetBoolean();
                if (play && current != null)
                {
                    GoTo(0);
                    await StartAsync(current, seek ?? resumePoint, autoplay && seek == null);
                }
                var key = current + tracks.GetRawText();
                if (trackKey != key || play)
                {
                    trackKey = key;
                    outputName.Text = linked.Length == 0 ? "" :
                        $"{Path.GetFileNameWithoutExtension(linked[trackChoice.SelectedIndex].GetProperty("path").GetString())} - timed.srt";
                    await LoadCaptionsAsync();
                }
                if (current == null && linked.Length > 0 && !play && !settingsChanged) GoTo(3);
                var skipped = state.GetProperty("skipped").GetInt32();
                if (skipped > 0) Notify($"Skipped {skipped} unsupported files or unmatched tracks.", InfoBarSeverity.Warning);
            }
            finally { busy = rendering = false; }
        }

        ReceivePathsAsync = async paths =>
        {
            if (busy || editor.Busy()) throw new InvalidOperationException("Finish the current action, then review these files again.");
            await ChangeAsync(new { op = "receive", paths }, savePosition: false);
            bool media = paths.Any(p => !new[] { ".srt", ".vtt" }.Contains(Path.GetExtension(p), StringComparer.OrdinalIgnoreCase));
            GoTo(media ? 1 : 3);
            Notify(media ? "Added to the queue. Choose Play when ready." : "Reviewed subtitle tracks added.");
        };

        async Task PickAsync(string op)
        {
            if (busy) return;
            var picker = new FileOpenPicker { SuggestedStartLocation = PickerLocationId.VideosLibrary };
            WinRT.Interop.InitializeWithWindow.Initialize(picker, Hwnd);
            string extensions = op == "attach" ? "srt vtt" :
                "mp4 m4v mov mkv avi wmv asf webm mpg mpeg ts m2ts mts 3gp mp3 m4a m4b aac flac wav wma ogg oga opus aif aiff srt vtt";
            foreach (var ext in extensions.Split(' ')) picker.FileTypeFilter.Add("." + ext);
            var files = await picker.PickMultipleFilesAsync();
            if (files.Count > 0) await ChangeAsync(new { op, paths = files.Select(f => f.Path).ToArray() });
        }
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control, async () => await GuardAsync(() => PickAsync("open")));
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift, async () => await GuardAsync(() => PickAsync("add")));
        AddAccelerator(VirtualKey.Left, VirtualKeyModifiers.Control, async () => await GuardAsync(() => ChangeAsync(new { op = "previous" })));
        AddAccelerator(VirtualKey.Right, VirtualKeyModifiers.Control, async () => await GuardAsync(() => ChangeAsync(new { op = "next" })));
        AddAccelerator(VirtualKey.L, VirtualKeyModifiers.Control, async () => await GuardAsync(() => PickAsync("attach")));
        AddAccelerator(VirtualKey.F, VirtualKeyModifiers.Control, () =>
        {
            present(AppWindowPresenterKind.Default);
            if (hostIndex == 1)
            {
                queueFilter.Focus(FocusState.Keyboard);
                queueFilter.SelectAll();
                return;
            }
            GoTo(3);
            search.Focus(FocusState.Keyboard);
            search.SelectAll();
        });
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            if (!busy && args.DataView.Contains(StandardDataFormats.StorageItems))
                args.AcceptedOperation = DataPackageOperation.Copy;
        };
        Root.Drop += async (_, args) =>
        {
            if (busy || !args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            var deferral = args.GetDeferral();
            try
            {
                await GuardAsync(async () =>
                {
                    var items = await args.DataView.GetStorageItemsAsync();
                    var paths = items.OfType<StorageFile>().Select(f => f.Path).ToArray();
                    if (paths.Length != items.Count) throw new InvalidOperationException("Drop local media or subtitle files, not folders.");
                    await ChangeAsync(new { op = "drop", paths });
                });
            }
            finally { deferral.Complete(); }
        };

        Button Indexed(string text, string op, ListView list, bool primary = false) => ActionButton(text, async () =>
        {
            int index = list == queue ? QueueIndex() : list.SelectedIndex;
            if (index < 0) throw new InvalidOperationException("Select an item first.");
            bool keepOpen = op == "remove" && cinemaPlayer != null;
            bool playing = cinemaPlayer?.PlaybackSession.PlaybackState == MediaPlaybackState.Playing;
            await ChangeAsync(new { op, index, keepOpen }, autoplay: !keepOpen || playing);
            if (op is "up" or "down" && queue.Items.Count != 0)
                FilterQueue(Math.Clamp(index + (op == "up" ? -1 : 1), 0, sources.Length - 1));
        }, primary);
        repeat.SelectionChanged += async (_, _) =>
        {
            if (rendering || repeat.SelectedIndex < 0) return;
            await GuardAsync(() => ChangeAsync(new { op = "repeat", mode = new[] { "Off", "All", "One" }[repeat.SelectedIndex] }));
        };
        speed.SelectionChanged += async (_, _) =>
        {
            if (rendering || speed.SelectedIndex < 0 || cinemaPlayer == null) return;
            await GuardAsync(async () =>
            {
                if (cinemaPlayer != null) cinemaPlayer.PlaybackSession.PlaybackRate = rates[speed.SelectedIndex];
                await CheckpointAsync();
            });
        };
        showCaptions.Click += async (_, _) => await GuardAsync(() => ChangeAsync(new { op = "captions", visible = showCaptions.IsChecked == true }));
        trackChoice.SelectionChanged += async (_, _) =>
        {
            if (!rendering && trackChoice.SelectedIndex >= 0)
                await GuardAsync(() => ChangeAsync(new { op = "track", index = trackChoice.SelectedIndex }));
        };
        queue.SelectionChanged += (_, _) =>
        {
            int index = QueueIndex();
            queuePath.Text = index >= 0 && index < sources.Length ? sources[index] : "";
        };
        queue.DoubleTapped += async (_, _) =>
        {
            if (QueueIndex() >= 0)
                await GuardAsync(() => ChangeAsync(new { op = "play", index = QueueIndex() }));
        };
        recent.DoubleTapped += async (_, _) =>
        {
            if (recent.SelectedIndex >= 0)
                await GuardAsync(() => ChangeAsync(new { op = "recent", index = recent.SelectedIndex }));
        };
        playlists.DoubleTapped += async (_, _) =>
        {
            if (playlists.SelectedIndex >= 0)
                await GuardAsync(() => ChangeAsync(new { op = "load_list", index = playlists.SelectedIndex }));
        };
        cues.ItemClick += async (_, args) => await GuardAsync(async () =>
        {
            if (args.ClickedItem is not CaptionCue cue) return;
            var session = cinemaPlayer?.PlaybackSession;
            if (session == null && current != null)
            {
                await ChangeAsync(new { op = "play", index = Array.IndexOf(sources, current) }, seek: cue.Start);
                return;
            }
            if (session?.CanSeek != true) throw new InvalidOperationException("Play this media first to seek to a caption.");
            session.Position = TimeSpan.FromMilliseconds(cue.Start);
            GoTo(0);
            await CheckpointAsync();
        });

        async Task ToggleAsync()
        {
            if (cinemaPlayer == null)
            {
                if (current == null) await PickAsync("open");
                else await ChangeAsync(new { op = "play", index = Array.IndexOf(sources, current) });
            }
            else if (cinemaPlayer.PlaybackSession.PlaybackState == MediaPlaybackState.Playing) cinemaPlayer.Pause();
            else cinemaPlayer.Play();
        }
        Task DelayAsync(int amount) => ChangeAsync(new { op = "delay", ms = Math.Clamp((int)delay.Value + amount, -600000, 600000) });
        Task ModeAsync(AppWindowPresenterKind mode) { present(mode); return Task.CompletedTask; }
        async Task SeekAsync(int? seconds)
        {
            var session = cinemaPlayer?.PlaybackSession;
            if (session == null && current != null)
            {
                long position = seconds == null ? 0 : Math.Max(0, resumePoint + seconds.Value * 1000);
                await ChangeAsync(new { op = "play", index = Array.IndexOf(sources, current) }, seek: position);
                return;
            }
            if (session?.CanSeek != true) throw new InvalidOperationException("Seeking is unavailable for this media.");
            session.Position = TimeSpan.FromSeconds(seconds == null ? 0 :
                Math.Clamp(session.Position.TotalSeconds + seconds.Value, 0, session.NaturalDuration.TotalSeconds));
        }
        Root.KeyDown += async (_, args) =>
        {
            if (args.Handled || busy || CinemaEditing(args.OriginalSource as DependencyObject) ||
                (InputKeyboardSource.GetKeyStateForCurrentThread(VirtualKey.Control) & Windows.UI.Core.CoreVirtualKeyStates.Down) != 0) return;
            var key = args.Key;
            if (key == VirtualKey.Space && args.OriginalSource is Button or CheckBox) return;
            if (key is not (VirtualKey.Space or VirtualKey.Left or VirtualKey.Right or VirtualKey.Home or VirtualKey.Up or VirtualKey.Down or
                VirtualKey.M or VirtualKey.C or VirtualKey.P or VirtualKey.F or VirtualKey.F11 or VirtualKey.Escape or (VirtualKey)219 or (VirtualKey)221)) return;
            args.Handled = true;
            await GuardAsync(async () =>
            {
                switch (key)
                {
                    case VirtualKey.P: present(AppWindowPresenterKind.CompactOverlay); break;
                    case VirtualKey.F or VirtualKey.F11: present(AppWindowPresenterKind.FullScreen); break;
                    case VirtualKey.Escape: present(AppWindowPresenterKind.Default); break;
                    case VirtualKey.Space: await ToggleAsync(); break;
                    case VirtualKey.Home: await SeekAsync(null); break;
                    case VirtualKey.Left or VirtualKey.Right: await SeekAsync(key == VirtualKey.Left ? -skipSeconds : skipSeconds); break;
                    case VirtualKey.Up or VirtualKey.Down:
                        if (cinemaPlayer != null)
                        {
                            cinemaPlayer.IsMuted = false;
                            cinemaPlayer.Volume = Math.Clamp(cinemaPlayer.Volume + (key == VirtualKey.Up ? .05 : -.05), 0, 1);
                        }
                        break;
                    case VirtualKey.M: if (cinemaPlayer != null) cinemaPlayer.IsMuted = !cinemaPlayer.IsMuted; break;
                    case VirtualKey.C:
                        if (trackChoice.SelectedIndex < 0) await PickAsync("attach");
                        else await ChangeAsync(new { op = "captions", visible = showCaptions.IsChecked != true });
                        break;
                    case (VirtualKey)219 or (VirtualKey)221: await DelayAsync((int)key == 219 ? -100 : 100); break;
                }
            });
        };
        surface.Tapped += async (_, args) =>
        {
            if (cinemaPlayer != null || busy || args.OriginalSource is not TextBlock) return;
            await GuardAsync(ToggleAsync);
        };
        Button Transport(string glyph, string action, Func<Task> run)
        {
            var button = IconButton(glyph, action);
            button.Click += async (_, _) => await GuardAsync(run);
            return button;
        }
        ToolTipService.SetToolTip(skipBack, "Skip back (Left)");
        ToolTipService.SetToolTip(skipForward, "Skip forward (Right)");
        ToolTipService.SetToolTip(speed, "Playback speed");
        ToolTipService.SetToolTip(showCaptions, "Toggle captions (C)");
        var controls = RustyUi.Toolbar(
            Transport("\uE892", "Previous item (Ctrl+Left)", () => ChangeAsync(new { op = "previous" })), skipBack,
            toggle, skipForward,
            Transport("\uE893", "Next item (Ctrl+Right)", () => ChangeAsync(new { op = "next" })),
            Transport("\uE71A", "Stop and rewind", async () =>
            {
                if (busy) return;
                await ChangeAsync(new { op = "stop" }, savePosition: false);
                playbackTimer.Stop();
                ReleasePlayback();
                timelineBar.Refresh();
                DrawCaptions();
                toggle.Content = "Play";
                Welcome(current == null ? null : "Ready to play");
            }), speed, repeat, showCaptions,
            Transport("\uEE49", "Picture-in-picture (P)", () => ModeAsync(AppWindowPresenterKind.CompactOverlay)),
            Transport("\uE740", "Fullscreen (F11)", () => ModeAsync(AppWindowPresenterKind.FullScreen)));
        description.TextTrimming = TextTrimming.CharacterEllipsis;
        description.VerticalAlignment = VerticalAlignment.Center;
        var nowPlaying = RustyUi.Cells((title, 1), (description, 1.45));
        var footer = Card(new StackPanel { Spacing = 5, Children = { libraryWarning, nowPlaying, timelineBar.Bar, controls } });
        footer.Padding = new Thickness(14, 9, 14, 10);
        footer.Margin = new Thickness(0, 10, 0, 0);
        Grid.SetRow(footer, PageArea.RowDefinitions.Count);
        PageArea.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        PageArea.Children.Add(footer);
        AddPage("Now playing", "\uE714", playingPage,
            () => initialized ? Task.CompletedTask : ChangeAsync(new { op = "library" }, false),
            ActionButton("Open files", () => PickAsync("open"), true));

        var queueActions = RustyUi.Toolbar(ActionButton("Shuffle", () => ChangeAsync(new { op = "shuffle" })),
            ActionButton("Clear queue", async () =>
            {
                if (await ConfirmAsync("Clear the queue?", "Playback will stop. No media files or playlists will be deleted.", "Clear"))
                    await ChangeAsync(new { op = "clear" });
            }));
        var selection = Card(new StackPanel
        {
            Spacing = 10, Children =
            {
                Heading("Selected file"), queuePath,
                RustyUi.Toolbar(Indexed("Play", "play", queue, true), Indexed("Play next", "next_up", queue),
                    Indexed("Remove", "remove", queue)),
                RustyUi.Toolbar(Indexed("Move up", "up", queue), Indexed("Move down", "down", queue))
            }
        });
        selection.Visibility = Visibility.Collapsed;
        var saveQueue = Card(new StackPanel
        {
            Spacing = 10, Children =
            {
                Heading("Queue order"), queueActions, playlistName, ActionButton("Save playlist", async () =>
                {
                    await ChangeAsync(new { op = "save_list", name = playlistName.Text });
                    playlistName.Text = "";
                    Notify(readOnly ? "Playlist kept for this session only." : "Playlist saved.",
                        readOnly ? InfoBarSeverity.Warning : InfoBarSeverity.Success);
                })
            }
        });
        var queuePanel = Card(new StackPanel
        {
            Spacing = 8, Children = { queueFilter, queueInfo, noMatches, queue }
        });
        var queuePage = CinemaWorkspace(queuePanel,
            new StackPanel { Spacing = 12, Children = { selection, saveQueue } }, 760, 1.55);
        queuePage.SizeChanged += (_, args) => queue.MaxHeight = Math.Clamp(args.NewSize.Height - 118, 200, 900);
        queue.SelectionChanged += (_, _) => selection.Visibility = ShowIf(QueueIndex() >= 0);
        queueBody.Children.Add(queuePage);
        AddPage("Play queue", "\uE8FD", new Grid { Children = { queueEmpty, queueBody } },
            commands: ActionButton("Add files", () => PickAsync("add"), true));
        playlists.SelectionChanged += async (_, _) =>
        {
            playlistTools.Visibility = Visibility.Collapsed;
            if (rendering || playlists.SelectedIndex < 0) return;
            var index = playlists.SelectedIndex;
            activePlaylist = null;
            await GuardAsync(async () =>
            {
                var info = await CallAsync(new { op = "inspect_list", index });
                if (playlists.SelectedIndex != index || cinemaClosed) return;
                rename.Text = info.GetProperty("name").GetString() ?? "";
                listFiles.ItemsSource = info.GetProperty("files").Deserialize<string[]>();
                activePlaylist = index;
                playlistTools.Visibility = Visibility.Visible;
            });
        };
        playlistTools.Children.Add(RustyUi.Toolbar(Indexed("Play", "load_list", playlists, true),
            Indexed("Append to queue", "append_list", playlists), ActionButton("Delete playlist", async () =>
            {
                if (playlists.SelectedIndex < 0) throw new InvalidOperationException("Select a playlist.");
                var index = playlists.SelectedIndex;
                if (await ConfirmAsync("Delete this playlist?", "Only the saved list will be removed, not its files.", "Delete"))
                    await ChangeAsync(new { op = "delete_list", index });
            })));
        playlistTools.Children.Add(rename);
        playlistTools.Children.Add(RustyUi.Toolbar(ActionButton("Rename", async () =>
        {
            if (activePlaylist is not int index) throw new InvalidOperationException("Select a playlist.");
            await ChangeAsync(new { op = "rename_list", index, name = rename.Text });
        }), ActionButton("Replace with queue", async () =>
        {
            if (activePlaylist is not int index) throw new InvalidOperationException("Select a playlist.");
            if (await ConfirmAsync("Replace playlist contents?", $"The selected playlist will contain the current {sources.Length} queued items. Media files are unchanged.", "Replace"))
                await ChangeAsync(new { op = "update_list", index });
        })));
        playlistTools.Children.Add(new Expander { Header = "Show files", Content = listFiles, HorizontalAlignment = HorizontalAlignment.Stretch });
        var playlistPanel = Card(new StackPanel { Spacing = 10, Children =
        {
            Heading("Saved playlists"), listsEmpty, playlists, playlistTools
        } });
        recentActions.Children.Add(Indexed("Resume", "recent", recent));
        recentActions.Children.Add(Indexed("Forget selected", "forget_one", recent));
        recentActions.Children.Add(ActionButton("Clear history", async () =>
        {
            if (await ConfirmAsync("Clear history?", "Forget recent media and their resume positions.", "Forget"))
                await ChangeAsync(new { op = "forget" });
        }));
        var historyPanel = Card(new StackPanel { Spacing = 10, Children =
        {
            Heading("Recent media"), recentEmpty, recent, recentActions
        } });
        AddPage("Library", "\uE8F1", CinemaWorkspace(playlistPanel, historyPanel, 812, .92));
        var trackPanel = Card(new StackPanel { Spacing = 10, Children =
        {
            trackChoice,
            RustyUi.Toolbar(ActionButton("Find nearby", () => ChangeAsync(new { op = "nearby" })),
                ActionButton("Reload", LoadCaptionsAsync), ActionButton("Unlink", () => ChangeAsync(new { op = "unlink" }))),
            trackStatus, delay, RustyUi.Toolbar(ActionButton("Apply delay", async () =>
            {
                if (!double.IsFinite(delay.Value)) throw new InvalidOperationException("Enter a delay in milliseconds.");
                await ChangeAsync(new { op = "delay", ms = (long)delay.Value });
            }), ActionButton("−100 ms", () => DelayAsync(-100)), ActionButton("+100 ms", () => DelayAsync(100)),
                ActionButton("Reset", () => ChangeAsync(new { op = "delay", ms = 0 }))),
            outputName,
            RustyUi.Toolbar(ActionButton("Save timed SRT", async () =>
            {
                if (await OpenFolderAsync() is not string folder) return;
                var output = await CallAsync(new { op = "export", folder, name = outputName.Text });
                Notify($"Saved {output.GetProperty("path")}", InfoBarSeverity.Success);
            }), ActionButton("Edit & export", editor.Open, true))
        } });
        var captionPanel = Card(new StackPanel { Spacing = 8, Children =
        {
            Row(Heading("Jump to caption"), new Grid(), ActionButton("Current", () =>
            {
                if (timeline.Length == 0) return Task.CompletedTask;
                search.Text = "";
                var now = cinemaPlayer?.PlaybackSession.Position.TotalMilliseconds ?? 0;
                var index = Array.FindIndex(timeline, c => c.End > now);
                cues.SelectedIndex = index >= 0 ? index : timeline.Length - 1;
                cues.ScrollIntoView(cues.SelectedItem);
                return Task.CompletedTask;
            })), search, noCues, cuesNotFound, cues
        } });
        var captions = CinemaWorkspace(trackPanel, captionPanel, 796, .85);
        captions.SizeChanged += (_, args) => cues.MaxHeight = Math.Clamp(args.NewSize.Height - 126, 200, 900);
        AddPage("Subtitles", "\uE7F0", captions,
            commands: ActionButton("Attach tracks", () => PickAsync("attach"), true));
        AddPage("Edit & export", "\uE70F", editor.Page, commands: ActionButton("Load selected track", editor.Open));
        var playback = Card(new StackPanel { Spacing = 10, Children =
        {
            Heading("Playback"), remember, pair, skip, Heading("Local library"), libraryLocation,
            Heading("Keyboard shortcuts"),
            CinemaNote("Space: play or pause · Arrows: skip or change volume · M: mute · Home: start"),
            CinemaNote("P: picture-in-picture · F or F11: fullscreen · Esc: return · C: captions · [ and ]: delay")
        } });
        var appearance = Card(new StackPanel { Spacing = 10, Children =
        {
            Heading("Subtitle appearance"), styleBackground,
            RustyUi.Tiles(new FrameworkElement[] { fontSize, opacity, lift }, 155, 3), bold,
            new Expander { Header = "Text color", Content = color, HorizontalAlignment = HorizontalAlignment.Stretch },
            ActionButton("Use default appearance", () =>
            {
                fontSize.Value = 28;
                opacity.Value = 72;
                lift.Value = 7;
                bold.IsChecked = true;
                color.Color = Microsoft.UI.Colors.White;
                Style(styleSample, styleBackground);
                return Task.CompletedTask;
            })
        } });
        AddPage("Settings", "\uE713", CinemaWorkspace(playback, appearance, 806, .92), commands: ActionButton("Apply", async () =>
        {
            if (busy) return;
            if (new[] { skip, fontSize, opacity, lift }.Any(input => !double.IsFinite(input.Value)))
                throw new InvalidOperationException("Enter a number for each setting.");
            await ChangeAsync(new
            {
                op = "settings", remember = remember.IsChecked == true, auto_pair = pair.IsChecked == true,
                skip_seconds = (int)skip.Value, sound = Sound(),
                appearance = new
                {
                    size = fontSize.Value, opacity = (int)opacity.Value, lift = (int)lift.Value,
                    color = new int[] { color.Color.R, color.Color.G, color.Color.B }, bold = bold.IsChecked == true
                }
            }, settingsChanged: true);
            Notify(readOnly ? "Settings applied for this session only." : "Playback and caption settings saved.",
                readOnly ? InfoBarSeverity.Warning : InfoBarSeverity.Success);
        }, true));
    }
}
