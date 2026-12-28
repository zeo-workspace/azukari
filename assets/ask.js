// azukari's windows on GNOME and other GTK desktops, run by gjs: the approval (a request
// with `items`) and the confirmation of a change (one with `lines`). Written and answered as
// ask.qml is: one line on stderr, the request's own word and then the answer. Closed, killed
// or not answered in time, it releases and changes nothing.

import Gdk from 'gi://Gdk?version=4.0';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';
import Pango from 'gi://Pango';

const request = null // AZUKARI-REQUEST
;

Gtk.init();
// GTK's own theme does not colour a label's warning; libadwaita's does.
const colours = new Gtk.CssProvider();
colours.load_from_string('label.warning { color: @warning_color; font-weight: bold; }');
Gtk.StyleContext.add_provider_for_display(
    Gdk.Display.get_default(), colours, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION);

const loop = new GLib.MainLoop(null, false);
let answered = false;

function answer(value) {
    if (answered)
        return;
    answered = true;
    printerr(request.nonce + JSON.stringify(value));
    loop.quit();
}

// Never as markup: the text holds what a program asked for.
function label(text, classes = [], wrap = Pango.WrapMode.WORD_CHAR) {
    return new Gtk.Label({
        label: text,
        use_markup: false,
        xalign: 0,
        hexpand: true,
        wrap: true,
        wrap_mode: wrap,
        selectable: false,
        css_classes: classes,
    });
}

const approval = request.items !== undefined;
const words = request.words;
// One question may be about several folders, each with a tick.
const folders = request.folders ?? [];
const refuse = () => answer(approval
    ? { release: [], folders: [], lasts: 'once' }
    : { yes: false });

const window = new Gtk.Window({
    title: 'azukari',
    default_width: 640,
    icon_name: 'dialog-password-symbolic',
});
window.connect('close-request', () => {
    refuse();
    return false;
});
const keys = new Gtk.ShortcutController({ scope: Gtk.ShortcutScope.GLOBAL });
keys.add_shortcut(new Gtk.Shortcut({
    trigger: Gtk.ShortcutTrigger.parse_string('Escape'),
    action: Gtk.CallbackAction.new(() => {
        refuse();
        return true;
    }),
}));
window.add_controller(keys);

const body = new Gtk.Box({
    orientation: Gtk.Orientation.VERTICAL,
    spacing: 12,
    margin_top: 18,
    margin_bottom: 18,
    margin_start: 18,
    margin_end: 18,
});
window.set_child(body);

body.append(label(request.heading, ['title-2']));
if (folders.length === 0) {
    body.append(label(
        approval ? request.folder : request.asked_by,
        ['dim-label'],
        Pango.WrapMode.CHAR));
}

const rows = new Gtk.Box({ orientation: Gtk.Orientation.VERTICAL, spacing: 12 });
body.append(new Gtk.ScrolledWindow({
    child: rows,
    vexpand: true,
    hscrollbar_policy: Gtk.PolicyType.NEVER,
    propagate_natural_height: true,
    max_content_height: 520,
}));

const ticks = [];
const places = [];
const ticked = all => all.flatMap((tick, i) => tick.active ? [i] : []);
let armed = false;
const yes = new Gtk.Button({ sensitive: false });

function refresh() {
    // Ticked, and for a folder that is.
    const chosen = ticked(ticks).filter(i => folders.length === 0 ||
        folders.some((one, at) => places[at].active && one.items.includes(i))).length;
    if (approval)
        yes.label = chosen === 0 ? words.release : words.release_some.replace('%1', chosen);
    yes.sensitive = armed && (!approval || chosen > 0);
}

if (folders.length > 0) {
    rows.append(label(words.folders, ['heading']));
    for (const one of folders) {
        // Whole, as the command: two folders may differ in the middle.
        const tick = new Gtk.CheckButton({
            child: label(one.name, [], Pango.WrapMode.CHAR),
            active: true,
        });
        tick.connect('toggled', refresh);
        places.push(tick);
        rows.append(tick);
    }
    rows.append(label(words.secrets, ['heading']));
}

for (const item of request.items ?? []) {
    const texts = new Gtk.Box({
        orientation: Gtk.Orientation.VERTICAL,
        spacing: 2,
        margin_start: 6,
    });
    texts.append(label(item.name, ['heading']));
    if (item.about !== '')
        texts.append(label(item.about, ['dim-label']));
    // Whole, never cut: the end is where a bad command would hide. For a jail this is the
    // program inside, and its options are below the row.
    texts.append(label(item.command, ['monospace'], Pango.WrapMode.CHAR));
    if (item.jail !== '')
        texts.append(label(item.jail, ['dim-label'], Pango.WrapMode.CHAR));
    if (item.only !== '')
        texts.append(label(item.only, ['dim-label'], Pango.WrapMode.CHAR));
    if (item.note !== '')
        texts.append(label(item.note, ['dim-label']));
    const without = label(item.without);
    texts.append(without);
    if (item.warning !== '')
        texts.append(label(item.warning, ['warning']));
    // What has a warning starts unticked.
    const tick = new Gtk.CheckButton({ child: texts, active: item.warning === '' });
    const showWithout = () => {
        without.visible = item.without !== '' && !tick.active;
    };
    showWithout();
    tick.connect('toggled', () => {
        showWithout();
        refresh();
    });
    ticks.push(tick);
    rows.append(tick);
    if (item.options !== '') {
        const options = new Gtk.Expander({
            label: item.count,
            child: label(item.options, ['monospace', 'dim-label'], Pango.WrapMode.CHAR),
            margin_start: 30,
        });
        // A window keeps its size when what is in it grows.
        options.connect('notify::expanded', () => window.set_default_size(640, -1));
        rows.append(options);
    }
}
for (const line of request.lines ?? [])
    rows.append(label(line));

let lasts = 'session';
if (approval && request.can_last) {
    const choices = new Gtk.Box({ spacing: 12 });
    choices.append(new Gtk.Label({ label: words.lasts }));
    let group = null;
    for (const [word, text] of [['session', words.session], ['once', words.once], ['hour', words.hour]]) {
        const choice = new Gtk.CheckButton({ label: text, active: word === lasts });
        if (group === null)
            group = choice;
        else
            choice.set_group(group);
        choice.connect('toggled', () => {
            if (choice.active)
                lasts = word;
        });
        choices.append(choice);
    }
    body.append(choices);
}

let left = request.seconds;
const clock = label('', ['dim-label']);
const showLeft = () => {
    clock.label = (approval ? words.denied : words.cancelled).replace('%1', left);
};
showLeft();
const no = new Gtk.Button({ label: approval ? words.deny : words.cancel });
no.connect('clicked', refuse);
if (!approval)
    yes.label = request.action;
yes.connect('clicked', () => answer(approval
    ? { release: ticked(ticks), folders: ticked(places), lasts: lasts }
    : { yes: true }));
const buttons = new Gtk.Box({ spacing: 12 });
buttons.append(clock);
buttons.append(no);
buttons.append(yes);
body.append(buttons);
refresh();

// A click or a key meant for the window that was here a moment ago approves nothing.
GLib.timeout_add(GLib.PRIORITY_DEFAULT, 800, () => {
    armed = true;
    refresh();
    return GLib.SOURCE_REMOVE;
});
GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, () => {
    left -= 1;
    showLeft();
    if (left <= 0)
        refuse();
    return left > 0;
});

window.present();
no.grab_focus();
loop.run();
