use super::*;

fn id(path: &str) -> Path {
    Path::try_from(path).unwrap()
}

fn fixture(mounts: &[&str]) -> Objects {
    let p = Props::from([
        ("Drive".into(), id("/drive").to_variant()),
        ("Size".into(), 1024_u64.to_variant()),
        ("Device".into(), b"/dev/sdx\0".to_vec().to_variant()),
        ("IdUsage".into(), "filesystem".to_variant()),
        ("IdUUID".into(), "01234".to_variant()),
        ("HintIgnore".into(), false.to_variant()),
        ("HintSystem".into(), false.to_variant()),
    ]);
    let paths = mounts
        .iter()
        .map(|m| format!("{m}\0").into_bytes())
        .collect::<Vec<_>>();
    Objects::from([
        (
            id("/drive"),
            Interfaces::from([(
                DRIVE.into(),
                Props::from([
                    ("TimeDetected".into(), 1234_u64.to_variant()),
                    ("TimeMediaDetected".into(), 3456_u64.to_variant()),
                    ("Removable".into(), true.to_variant()),
                    ("Ejectable".into(), true.to_variant()),
                ]),
            )]),
        ),
        (
            id("/disk"),
            Interfaces::from([
                (BLOCK.into(), p),
                (
                    FS.into(),
                    Props::from([("MountPoints".into(), paths.to_variant())]),
                ),
            ]),
        ),
    ])
}

fn set(objects: &mut Objects, key: &str, interface: &str, property: &str, value: impl ToVariant) {
    objects
        .get_mut(&id(key))
        .unwrap()
        .get_mut(interface)
        .unwrap()
        .insert(property.into(), value.to_variant());
}

fn action(objects: &Objects) -> Option<Request> {
    snapshot(objects)[0].volumes[0].action.clone()
}

#[test]
fn actions_follow_media_and_mount_state() {
    let objects = fixture(&[]);
    let drive = &snapshot(&objects)[0];
    assert_eq!(drive.device, "/dev/sdx");
    assert_eq!(drive.eject.as_ref().unwrap().method, "Eject");
    assert_eq!(action(&objects).unwrap().method, "Mount");
    for path in ["/media/test/data", "/run/media/test/SD", "/mnt/notes"] {
        let mounted = fixture(&[path]);
        assert_eq!(action(&mounted).unwrap().method, "Unmount");
        assert!(snapshot(&mounted)[0].eject.is_none());
        assert!(!action(&objects).unwrap().available(&snapshot(&mounted)));
    }
}

#[test]
fn reject_system_ambiguous_and_unknown_mount_paths() {
    for path in [
        "/",
        "/boot/efi",
        "/media",
        "/home",
        "/mnt/../etc",
        "relative",
        "/mediax/test",
        "/mnt/bad\0path",
    ] {
        let o = fixture(&[path]);
        assert_eq!(action(&o), None);
        assert!(snapshot(&o)[0].eject.is_none());
    }
    assert_eq!(action(&fixture(&["/mnt/a", "/mnt/b"])), None);
    let mut o = fixture(&[]);
    set(&mut o, "/disk", FS, "MountPoints", false);
    assert_eq!(action(&o), None);
    assert!(snapshot(&o)[0].eject.is_none());
}

#[test]
fn protect_non_data_volumes_and_fixed_drives() {
    let mut o = fixture(&[]);
    set(&mut o, "/drive", DRIVE, "Removable", false);
    assert_eq!(action(&o), None);
    assert!(snapshot(&o)[0].eject.is_none());
    let mut o = fixture(&[]);
    set(&mut o, "/disk", BLOCK, "HintSystem", true);
    assert_eq!(action(&o), None);
    let mut o = fixture(&[]);
    set(&mut o, "/disk", BLOCK, "IdUsage", "crypto");
    assert_eq!(action(&o), None);
    assert!(!data_partition(&Props::from([(
        "Type".into(),
        "C12A7328-F81F-11D2-BA4B-00A0C93EC93B".to_variant()
    )])));
}

#[test]
fn stale_requests_do_not_follow_reused_paths() {
    let mut o = fixture(&[]);
    let before = action(&o).unwrap();
    set(&mut o, "/drive", DRIVE, "TimeMediaDetected", 9876_u64);
    assert!(!before.available(&snapshot(&o)));
    let before = action(&o).unwrap();
    set(&mut o, "/disk", BLOCK, "IdUUID", "new");
    assert!(!before.available(&snapshot(&o)));
    let before = action(&fixture(&["/mnt/data"])).unwrap();
    assert!(!before.available(&snapshot(&fixture(&["/mnt/other"]))));
}

#[test]
fn partition_order_and_shared_eject() {
    let mut o = fixture(&[]);
    let part = o[&id("/disk")].clone();
    let disk = o.get_mut(&id("/disk")).unwrap();
    disk.remove(FS);
    disk.insert(TABLE.into(), Props::new());
    for (n, offset) in [512_u64, 0].into_iter().enumerate() {
        let mut p = part.clone();
        p.insert(
            PART.into(),
            Props::from([
                ("Table".into(), id("/disk").to_variant()),
                ("Offset".into(), offset.to_variant()),
            ]),
        );
        o.insert(id(&format!("/p{n}")), p);
    }
    let d = &snapshot(&o)[0];
    assert_eq!(d.volumes.len(), 2);
    assert_eq!(d.volumes[0].offset, 0);
    assert!(d.eject.is_some());
    set(&mut o, "/p0", FS, "MountPoints", vec![b"/mnt/x\0".to_vec()]);
    assert!(snapshot(&o)[0].eject.is_none());
}

#[test]
fn require_explicit_cached_health() {
    let mut o = fixture(&[]);
    let info = o.get_mut(&id("/drive")).unwrap();
    assert_eq!(health(info), None);
    let mut p = Props::from([
        ("SmartEnabled".into(), true.to_variant()),
        ("SmartFailing".into(), false.to_variant()),
    ]);
    info.insert(ATA.into(), p.clone());
    assert_eq!(health(info), None);
    p.insert("SmartUpdated".into(), 12_u64.to_variant());
    p.insert("SmartNumBadSectors".into(), 1_i64.to_variant());
    info.insert(ATA.into(), p);
    assert!(health(info).unwrap().0);
    info.insert(
        NVME.into(),
        Props::from([
            ("SmartUpdated".into(), 12_u64.to_variant()),
            (
                "SmartCriticalWarning".into(),
                Vec::<String>::new().to_variant(),
            ),
            ("SmartTemperature".into(), 309_u16.to_variant()),
        ]),
    );
    assert_eq!(
        health(info),
        Some((false, "No SMART warnings  ·  36 °C".into()))
    );
}

#[test]
fn empty_and_dangling_devices() {
    assert!(snapshot(&Objects::new()).is_empty());
    let mut o = fixture(&[]);
    o.remove(&id("/drive"));
    assert!(snapshot(&o).is_empty());
    assert_eq!(clean("SD\nCARD\u{202e}"), "SD�CARD�");
}
