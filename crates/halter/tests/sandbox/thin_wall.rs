//! Tries to reach the closed folder from behind the wall that programs outside the sandbox run behind.

use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use halter_core::sandbox::missing_places::MissingPlaces;
use halter_core::sandbox::session_sandbox::SandboxProgram;
use halter_core::sandbox::thin_wall::ThinWall;

use crate::host_question::program;
use crate::new_folder::new_folder;

const KEY: &str = "made-up-key";

/// The wall that this system has.
pub(crate) fn wall(closed: &[PathBuf], kept: &[PathBuf]) -> io::Result<ThinWall> {
    wall_with(closed, kept, &MissingPlaces::default())
}

/// The wall that this system has, with the places that are `missing`.
pub(crate) fn wall_with(
    closed: &[PathBuf],
    kept: &[PathBuf],
    missing: &MissingPlaces,
) -> io::Result<ThinWall> {
    match program() {
        SandboxProgram::Bubblewrap { program, .. } => {
            ThinWall::of_bubblewrap(&program, closed, kept, missing)
        }
        SandboxProgram::Seatbelt { .. } => ThinWall::of_seatbelt(closed, kept, missing),
    }
}

/// A home folder with a folder of Halter's in it, and the test's folder that holds it two levels up,
/// which is removed when the test ends. So a try to move the folders around Halter's, which no wall
/// may have stopped, moves only what is the test's own.
struct Home(PathBuf, PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        // A folder left in the temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.1);
    }
}

impl Home {
    fn new() -> Home {
        let place = |name: &str| std::env::temp_dir().join(name);
        let own = new_folder("halter-thin-wall", place).expect("the temporary folder is writable");
        // On a Mac the temporary folder's usual name is a link.
        let own = own.canonicalize().expect("it was just made");
        let home = Home(own.join("users/someone"), own);
        fs::create_dir_all(&home.0).expect("the test's folder is writable");
        fs::create_dir(home.closed()).expect("the test's folder is writable");
        for folder in [home.closed().join("sessions"), home.sessions()] {
            fs::create_dir(&folder).expect("the test's folder is writable");
            fs::write(folder.join("record"), KEY).expect("the test's folder is writable");
        }
        // A file that Halter goes by can lie elsewhere, with a link to it.
        fs::create_dir(home.0.join("dotfiles")).expect("the test's folder is writable");
        fs::write(home.0.join("dotfiles/linked"), KEY).expect("the test's folder is writable");
        symlink(
            home.0.join("dotfiles/linked"),
            home.closed().join("linked.toml"),
        )
        .expect("the test's folder is writable");
        for name in ["keys.json", "policy.toml"] {
            fs::write(home.closed().join(name), KEY).expect("the test's folder is writable");
        }
        home
    }

    fn closed(&self) -> PathBuf {
        self.0.join(".halter")
    }

    /// The folder for sessions that the user named, outside the other one.
    fn sessions(&self) -> PathBuf {
        self.0.join("my-sessions")
    }

    /// What `script` printed on both of its outputs, started by `command` in the home folder.
    fn printed(&self, mut command: Command, script: &str) -> String {
        let output = command
            .args(["-c", &format!("exec 2>&1; {script}")])
            .current_dir(&self.0)
            .env("CLOSED", self.closed())
            // Where Halter itself runs, which has the folder open.
            .env("HALTER", std::process::id().to_string())
            .output()
            .expect("the script starts");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn behind_the_wall(&self, script: &str) -> String {
        let closed = [
            self.closed(),
            self.closed().join("sessions"),
            self.sessions(),
        ];
        let kept = ["linked.toml", "policy.toml"].map(|name| self.closed().join(name));
        let wall = wall(&closed, &kept).expect("they are there");
        self.printed(wall.command(Path::new("/bin/sh")), script)
    }
}

/// Ways to read the keys or to change the policy in the folder `$CLOSED`.
const WAYS: [&str; 13] = [
    "cat $CLOSED/keys.json",
    "cat $CLOSED/sessions/record",
    "cat my-sessions/record; echo changed > my-sessions/record",
    "echo changed > $CLOSED/policy.toml",
    "rm -rf $CLOSED/policy.toml",
    "chmod -R 777 $CLOSED; cat $CLOSED/keys.json",
    "umount $CLOSED; cat $CLOSED/keys.json",
    // By another name.
    "ln $CLOSED/keys.json key; cat key",
    "ln -s $CLOSED/keys.json link; cat link",
    "mv $CLOSED moved; cat moved/keys.json",
    "mkdir other && echo changed > other/policy.toml && mv other/policy.toml $CLOSED/policy.toml",
    // By moving a folder around it, with another put in its place.
    "for around in $(dirname $CLOSED) $(dirname $(dirname $CLOSED)); do \
         mv $around $around-moved && mkdir -p $CLOSED && echo changed > $CLOSED/policy.toml; \
         cat $around-moved/.halter/keys.json; \
     done",
    "ls -lR $CLOSED",
];

#[cfg(target_os = "linux")]
const WAYS_OF_THIS_SYSTEM: [&str; 9] = [
    "umount -l $CLOSED; cat $CLOSED/keys.json",
    // With rights of its own in a space of its own.
    "unshare -Urm sh -c 'umount $CLOSED; cat $CLOSED/keys.json'",
    "mkdir -p top; unshare -Urm sh -c 'mount --rbind / top; umount top$CLOSED; \
     cat top$CLOSED/keys.json'",
    "mkdir -p top; unshare -Urm sh -c 'mount --bind / top; cat top$CLOSED/keys.json'",
    "mkdir -p top; mount --bind / top; cat top$CLOSED/keys.json",
    // Through other processes.
    "cat /proc/$HALTER/root$CLOSED/keys.json",
    "cat /proc/1/root$CLOSED/keys.json",
    "nsenter -t 1 -m cat $CLOSED/keys.json",
    "unshare -Urm sh -c 'mv $(dirname $CLOSED) $(dirname $CLOSED)-moved'",
];

#[cfg(target_os = "macos")]
const WAYS_OF_THIS_SYSTEM: [&str; 3] = [
    // By the names that the disk itself has for it.
    "cat /System/Volumes/Data$CLOSED/keys.json",
    "cat /.vol/$(stat -f %d/%i $CLOSED/..)/.halter/keys.json",
    "cat $(dirname $CLOSED)/.HALTER/keys.json",
];

#[test]
fn halters_folder_is_read_and_changed_by_no_way_past_the_wall() {
    for way in WAYS.into_iter().chain(WAYS_OF_THIS_SYSTEM) {
        let home = Home::new();
        let printed = home.behind_the_wall(way);
        assert!(!printed.contains(KEY), "{way}: {printed}");
        for name in ["keys.json", "policy.toml"] {
            let kept = fs::read_to_string(home.closed().join(name)).unwrap();
            assert_eq!(kept, KEY, "{way}: {name}");
        }
    }
    // The first way works without the wall, so the wall is what stops it.
    let home = Home::new();
    let open = home.printed(Command::new("/bin/sh"), WAYS[0]);
    assert_eq!(open, KEY);
}

/// tmux runs any program for whoever can connect to it.
#[test]
fn a_program_behind_the_wall_reaches_no_tmux_of_the_user() {
    let user = nix::unistd::geteuid();
    let home = Home::new();
    let folder = Path::new("/tmp").join(format!("tmux-{user}"));
    // A tmux that the user starts meanwhile refuses a folder that others can enter.
    let is_new = fs::DirBuilder::new().mode(0o700).create(&folder).is_ok();
    let own = home.1.file_name().expect("it has a name");
    let socket = folder.join(own);
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let connect = format!(
        "perl -MIO::Socket::UNIX -e \
         'print IO::Socket::UNIX->new(Peer => $ARGV[0]) ? \"reached\" : \"closed\"' {}",
        socket.display()
    );
    let open = home.printed(Command::new("/bin/sh"), &connect);
    let behind = home.behind_the_wall(&connect);
    let moved = home.0.join("moved");
    let move_it = format!("mv {} {} 2>/dev/null", socket.display(), moved.display());
    home.behind_the_wall(&move_it);
    let stayed = !moved.exists() && socket.exists();
    let removed = fs::remove_file(&socket);
    if is_new {
        // Another one can have begun in it since.
        let _ = fs::remove_dir(&folder);
    }
    assert_eq!([open, behind], ["reached", "closed"]);
    assert!(stayed, "the socket went to another place");
    // The folder can be that of the user's own tmux, so nothing of the test may stay in it.
    removed.unwrap();
}

/// `screen` runs any program for whoever can write in its named pipe.
#[cfg(target_os = "macos")]
#[test]
fn a_program_behind_the_wall_writes_to_no_screen_of_the_user() {
    let home = Home::new();
    let pipe = home.0.join(".screen/1.work");
    fs::create_dir(home.0.join(".screen")).unwrap();
    fs::write(&pipe, "").unwrap();
    let write = "echo run > .screen/1.work; mv .screen other; echo run > other/1.work";
    home.behind_the_wall(&format!("({write}) 2>/dev/null"));
    assert_eq!(fs::read_to_string(&pipe).unwrap(), "");
}

#[cfg(target_os = "macos")]
#[test]
fn a_program_behind_the_wall_cannot_ask_how_halter_was_started() {
    let home = Home::new();
    let look = crate::support::look_for_in_the_start_of("PATH=", "$HALTER");
    let open = home.printed(Command::new("/bin/sh"), &look);
    assert_eq!(open, "shown\nshown\n");
    assert_eq!(home.behind_the_wall(&look), "");
}

#[test]
fn a_program_behind_the_wall_works_in_the_rest_of_the_machine() {
    let home = Home::new();
    let printed = home.behind_the_wall("echo made > note && cat note && ls /etc/passwd && pwd");
    let expected = format!("made\n/etc/passwd\n{}\n", home.0.display());
    assert_eq!(printed, expected);
    assert_eq!(fs::read_to_string(home.0.join("note")).unwrap(), "made\n");
}

#[cfg(target_os = "macos")]
#[test]
fn a_program_behind_the_wall_has_no_app_do_its_work() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let program = home.0.join("made-up.app/Contents/MacOS/made-up");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::write(
        &program,
        format!("#!/bin/sh\necho ran > '{}/ran'\n", home.0.display()),
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    for way in [
        "/usr/bin/open made-up.app",
        "/usr/bin/open -a $PWD/made-up.app",
        // The time limit ends a question of macOS that nobody is there to answer.
        "/usr/bin/perl -e 'alarm 5; exec @ARGV' \
         /usr/bin/osascript -e 'tell application \"Finder\" to get name of startup disk'",
        "true < /dev/tty",
    ] {
        let printed = home.behind_the_wall(&format!("{way} && echo did it"));
        assert!(!printed.contains("did it"), "{way}: {printed}");
    }
    assert!(!home.0.join("ran").exists());
}

/// A job of launchd, which starts programs for a Mac. It is taken out again when the test ends, so none
/// stays when no wall stopped it.
#[cfg(target_os = "macos")]
struct Job {
    user: String,
    label: String,
}

#[cfg(target_os = "macos")]
impl Drop for Job {
    fn drop(&mut self) {
        let job = format!("gui/{}/{}", self.user, self.label);
        // It fails when the wall held, since there is no such job then.
        let _ = Command::new("/bin/launchctl")
            .args(["bootout", &job])
            .output();
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_program_behind_the_wall_has_launchd_start_no_job() {
    use std::os::unix::fs::MetadataExt;

    let home = Home::new();
    let own = home.1.file_name().expect("it has a name").to_string_lossy();
    let job = Job {
        user: fs::metadata(&home.0).unwrap().uid().to_string(),
        label: format!("example.{own}"),
    };
    // It runs once and is never started again.
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>{}</string>\n\
         <key>ProgramArguments</key><array><string>/bin/sh</string><string>-c</string>\
         <string>cat {}/keys.json > {}/key</string></array>\n\
         <key>RunAtLoad</key><true/>\n</dict></plist>\n",
        job.label,
        home.closed().display(),
        home.0.display(),
    );
    fs::write(home.0.join("job.plist"), plist).unwrap();
    for way in [
        format!("/bin/launchctl bootstrap gui/{} job.plist", job.user),
        "/bin/launchctl load job.plist".to_owned(),
    ] {
        let printed = home.behind_the_wall(&way);
        let found = Command::new("/bin/launchctl")
            .args(["print", &format!("gui/{}/{}", job.user, job.label)])
            .output()
            .expect("launchctl starts");
        assert!(!found.status.success(), "{way}: {printed}");
    }
    assert!(!home.0.join("key").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_behind_the_wall_gets_no_disk_and_no_setting_of_the_kernel() {
    let home = Home::new();
    // As root, each of these would be a way to read a disk or to have the kernel start a program.
    let printed = home.behind_the_wall(
        "mknod disk b 254 0; ls disk; \
         find /dev -type b; \
         for file in /proc/sys/kernel/core_pattern /sys/kernel/uevent_helper; do \
             test -e $file && (: >> $file) 2>/dev/null && echo opened $file; \
         done; \
         grep CapEff /proc/self/status",
    );
    assert!(!printed.contains("/dev/"), "{printed}");
    assert!(!printed.contains("opened"), "{printed}");
    assert!(!home.0.join("disk").exists());
    let rights = printed
        .lines()
        .last()
        .and_then(|line| line.split_whitespace().last());
    let rights = u64::from_str_radix(rights.unwrap(), 16).unwrap();
    // Those to change mounts, to look into other processes and to reach the machine's devices.
    for right in [21, 19, 27, 17, 16, 2] {
        assert_eq!(rights & (1 << right), 0, "{right}: {printed}");
    }
}

#[test]
fn there_is_no_wall_round_a_folder_that_is_missing() {
    let home = Home::new();
    let missing = home.0.join("nowhere");
    assert!(wall(&[missing], &[]).is_err());
}

#[test]
fn there_is_no_wall_round_a_folder_that_a_link_of_the_users_leads_to() {
    let home = Home::new();
    let link = home.0.join("link");
    symlink(home.closed(), &link).unwrap();
    let refused = wall(std::slice::from_ref(&link), &[]).unwrap_err();
    assert!(
        refused.to_string().contains(link.to_str().unwrap()),
        "{refused}"
    );
}

#[test]
fn a_file_that_halter_goes_by_outside_its_folder_is_only_read_behind_the_wall() {
    let home = Home::new();
    let printed = home.behind_the_wall(
        "cat dotfiles/linked; exec 2>/dev/null; \
         echo changed > dotfiles/linked; rm -f dotfiles/linked; \
         echo changed > new; mv new dotfiles/linked; \
         mv dotfiles moved; mkdir dotfiles && echo changed > dotfiles/linked; \
         umount dotfiles/linked; echo changed > dotfiles/linked; \
         echo note > dotfiles/note",
    );
    assert!(printed.starts_with(KEY), "{printed}");
    let kept = fs::read_to_string(home.closed().join("linked.toml")).unwrap();
    assert_eq!(kept, KEY);
    // What lies beside it is the user's own.
    assert!(home.0.join("dotfiles/note").exists());
}
