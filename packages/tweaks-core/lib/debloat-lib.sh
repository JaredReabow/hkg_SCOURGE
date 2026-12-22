# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Shared first-party helpers for the Tweaks debloat plugins. Sourced by each
# tweaks-debloat-*/bin/debloat-apply.sh helper and by the runtime restore copy
# kept under /rw_data/tweaks/debloat/<short>/ for uninstall cleanup.
#
# Every original file is snapshotted with exact bytes, mode, uid, gid and
# extended attributes before any write. Restore puts those exact bytes and
# metadata back. Logs stay under /log_data. State/backups stay under the
# core-owned /rw_data/tweaks/debloat tree.

DBL_ROOT=${DEBLOAT_ROOT:-}
case "$DBL_ROOT" in
    /|"") DBL_ROOT= ;;
    */) DBL_ROOT=${DBL_ROOT%/} ;;
esac
if [ -n "${PLUGIN:-}" ]; then
    if [ -n "${DEBLOAT_STATE_DIR:-}" ]; then
        DBL_STATE_BASE=${DEBLOAT_STATE_DIR%/}
    elif [ -n "$DBL_ROOT" ]; then
        DBL_STATE_BASE="$DBL_ROOT/rw_data/tweaks/debloat"
    else
        DBL_STATE_BASE=/rw_data/tweaks/debloat
    fi
    DBL_STATE="$DBL_STATE_BASE/$PLUGIN"
    DBL_SNAP="$DBL_STATE/snap"
    DBL_LOG="${DEBLOAT_LOG_FILE:-$DBL_ROOT/log_data/debloat-$PLUGIN.log}"
fi
DBL_REMOUNTED=0

dbl_log() {
    [ -n "${PLUGIN:-}" ] || return 0
    ts=$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null) || ts=unknown
    line="$ts debloat-$PLUGIN $*"
    dir=${DBL_LOG%/*}
    [ -d "$dir" ] || mkdir -p "$dir" 2>/dev/null || return 0
    if [ -f "$DBL_LOG" ]; then
        sz=$(wc -c < "$DBL_LOG" 2>/dev/null | tr -d ' \n')
        case "$sz" in
            ''|*[!0-9]*) ;;
            *)
                if [ "$sz" -gt 32768 ]; then
                    tmp="$DBL_LOG.tmp.$$"
                    if tail -c 16384 "$DBL_LOG" > "$tmp" 2>/dev/null; then
                        mv -f "$tmp" "$DBL_LOG" 2>/dev/null ||
                            rm -f "$tmp" 2>/dev/null || true
                    else
                        rm -f "$tmp" 2>/dev/null || true
                    fi
                fi
                ;;
        esac
    fi
    printf '%s\n' "$line" >> "$DBL_LOG" 2>/dev/null || true
}

dbl_release_root() {
    if [ "${DBL_REMOUNTED:-0}" = 1 ]; then
        sync 2>/dev/null || true
        if ! mount -o remount,ro / >/dev/null 2>&1; then
            dbl_log "WARN: could not remount / read-only"
        fi
        DBL_REMOUNTED=0
    fi
}

dbl_signal_cleanup() {
    dbl_release_root
    exit 130
}

dbl_begin_rw() {
    if [ -n "$DBL_ROOT" ]; then
        return 0
    fi
    opts=""
    while read -r dev mnt fstype opts_rest rest; do
        if [ "$mnt" = "/" ]; then
            opts=$opts_rest
            break
        fi
    done < /proc/mounts 2>/dev/null
    case ",$opts," in
        *,ro,*)
            if ! mount -o remount,rw / >/dev/null 2>&1; then
                dbl_log "ERROR: cannot remount / read-write"
                return 1
            fi
            DBL_REMOUNTED=1
            # Never use an EXIT trap here: command substitutions inherit it in
            # the vendor /bin/sh and would remount / read-only mid-helper.
            # Helpers call dbl_release_root explicitly at their exit point.
            trap dbl_signal_cleanup HUP INT TERM
            ;;
    esac
    return 0
}

dbl_die() {
    dbl_log "ERROR: $*"
    dbl_release_root
    exit 1
}

dbl_rpath() {
    # Prefix a production absolute path with the test/root prefix, if any.
    if [ -n "$DBL_ROOT" ]; then
        printf '%s%s\n' "$DBL_ROOT" "$1"
    else
        printf '%s\n' "$1"
    fi
}

dbl_sha_file() {
    [ -f "$1" ] || return 1
    line=$(sha256sum "$1" 2>/dev/null) || return 1
    out=${line%% *}
    case "$out" in
        ????????????????????????????????????????????????????????????????) ;;
        *) return 1 ;;
    esac
    case "$out" in
        *[!0-9a-f]*) return 1 ;;
    esac
    printf '%s\n' "$out"
}

dbl_current_sha() {
    if [ -e "$1" ] || [ -L "$1" ]; then
        dbl_sha_file "$1" || return 1
    else
        printf 'absent\n'
    fi
}

dbl_snap_init() {
    mkdir -p "$DBL_SNAP" 2>/dev/null || return 1
    chmod 700 "$DBL_STATE" "$DBL_SNAP" 2>/dev/null || true
    return 0
}

dbl_meta_get() {
    # dbl_meta_get KEY FIELD
    key=$1
    field=$2
    [ -f "$DBL_SNAP/$key.meta" ] || return 0
    while IFS='=' read -r k v; do
        if [ "$k" = "$field" ]; then
            printf '%s\n' "$v"
            return 0
        fi
    done < "$DBL_SNAP/$key.meta"
}

dbl_restore_xattrs() {
    key=$1
    path=$2
    xf="$DBL_SNAP/$key.xattr"
    want_names="$DBL_SNAP/$key.wantnames.$$"
    want_attrs="$DBL_SNAP/$key.wantattrs.$$"
    cur_names="$DBL_SNAP/$key.curnames.$$"
    cur_attrs="$DBL_SNAP/$key.curattrs.$$"
    cur_dump="$DBL_SNAP/$key.curdump.$$"
    final_dump="$DBL_SNAP/$key.finaldump.$$"
    final_attrs="$DBL_SNAP/$key.finalattrs.$$"
    tmp="$DBL_SNAP/$key.xattr.restore.$$"
    # A file snapshot always creates the getfattr dump (empty means the
    # original carried no attributes). A missing dump is corrupt: refuse
    # rather than silently treating the original as attribute-free and
    # stripping labels.
    if [ ! -f "$xf" ]; then
        dbl_log "ERROR: missing xattr snapshot for $key"
        return 1
    fi
    rm -f "$want_names" "$want_attrs" "$cur_names" "$cur_attrs" \
          "$cur_dump" "$final_dump" "$final_attrs" "$tmp" 2>/dev/null || true
    if ! tail -n +2 "$xf" > "$want_attrs" 2>/dev/null ||
       ! cut -d= -f1 "$want_attrs" > "$want_names" 2>/dev/null; then
        rm -f "$want_names" "$want_attrs" 2>/dev/null || true
        dbl_log "ERROR: cannot parse xattr snapshot for $key"
        return 1
    fi
    if [ -s "$want_attrs" ]; then
        if ! printf '# file: %s\n' "$path" > "$tmp" 2>/dev/null ||
           ! cat "$want_attrs" >> "$tmp" 2>/dev/null; then
            rm -f "$tmp" "$want_names" "$want_attrs" 2>/dev/null || true
            dbl_log "ERROR: cannot stage xattr restore for $path"
            return 1
        fi
        if ! setfattr --restore="$tmp" >/dev/null 2>&1; then
            rm -f "$tmp" "$want_names" "$want_attrs" 2>/dev/null || true
            dbl_log "ERROR: xattr restore failed for $path"
            return 1
        fi
        rm -f "$tmp" 2>/dev/null || true
    fi
    # Exactness: drop any attribute a new inode inherited (for example the
    # kernel-assigned SMACK64 label) that the original file did not carry.
    # Enumeration failures are fatal: certifying without knowing the current
    # attribute set could leave foreign labels in place.
    if ! getfattr --absolute-names --dump -m- "$path" > "$cur_dump" 2>/dev/null; then
        rm -f "$cur_dump" "$cur_names" "$cur_attrs" \
              "$want_names" "$want_attrs" 2>/dev/null || true
        dbl_log "ERROR: cannot enumerate xattrs on $path"
        return 1
    fi
    if ! tail -n +2 "$cur_dump" > "$cur_attrs" 2>/dev/null ||
       ! cut -d= -f1 "$cur_attrs" > "$cur_names" 2>/dev/null; then
        rm -f "$cur_dump" "$cur_names" "$cur_attrs" \
              "$want_names" "$want_attrs" 2>/dev/null || true
        dbl_log "ERROR: cannot parse xattr list for $path"
        return 1
    fi
    while IFS= read -r name; do
        [ -n "$name" ] || continue
        if ! grep -Fqx -- "$name" "$want_names" 2>/dev/null; then
            if ! setfattr -x "$name" "$path" >/dev/null 2>&1; then
                rm -f "$cur_dump" "$cur_names" "$cur_attrs" \
                      "$want_names" "$want_attrs" 2>/dev/null || true
                dbl_log "ERROR: could not remove extra xattr $name on $path"
                return 1
            fi
        fi
    done < "$cur_names"
    rm -f "$cur_dump" "$cur_names" "$cur_attrs" 2>/dev/null || true
    # Verify the final attribute names and values match the snapshot exactly.
    if ! getfattr --absolute-names --dump -m- "$path" > "$final_dump" 2>/dev/null; then
        rm -f "$final_dump" "$want_names" "$want_attrs" 2>/dev/null || true
        dbl_log "ERROR: cannot verify xattrs on $path"
        return 1
    fi
    if ! tail -n +2 "$xf" 2>/dev/null | LC_ALL=C sort > "$want_attrs" 2>/dev/null ||
       ! tail -n +2 "$final_dump" 2>/dev/null | LC_ALL=C sort > "$final_attrs" 2>/dev/null ||
       ! cmp -s "$want_attrs" "$final_attrs" 2>/dev/null; then
        rm -f "$final_dump" "$final_attrs" "$want_names" "$want_attrs" 2>/dev/null || true
        dbl_log "ERROR: xattr verification failed for $path"
        return 1
    fi
    rm -f "$final_dump" "$final_attrs" "$want_names" "$want_attrs" 2>/dev/null || true
    return 0
}

dbl_snap_ensure() {
    key=$1
    path=$2
    dbl_snap_init || { dbl_log "ERROR: cannot create snapshot dir"; return 1; }
    if [ -f "$DBL_SNAP/$key.kind" ]; then
        return 0
    fi
    if [ -L "$path" ]; then
        dbl_log "ERROR: refusing symlink target $path"
        return 1
    fi
    if [ -e "$path" ]; then
        [ -f "$path" ] || { dbl_log "ERROR: target is not a regular file: $path"; return 1; }
        set -- $(stat -c '%a %u %g' "$path" 2>/dev/null) || {
            dbl_log "ERROR: stat failed for $path"; return 1;
        }
        [ "$#" -eq 3 ] || { dbl_log "ERROR: stat parse failed for $path"; return 1; }
        mode=$1; uid=$2; gid=$3
        sha=$(dbl_sha_file "$path") || {
            dbl_log "ERROR: cannot hash $path"; return 1;
        }
        cp "$path" "$DBL_SNAP/$key.orig" 2>/dev/null || {
            dbl_log "ERROR: cannot back up $path"; return 1;
        }
        chmod 600 "$DBL_SNAP/$key.orig" 2>/dev/null || true
        bsha=$(dbl_sha_file "$DBL_SNAP/$key.orig") || {
            dbl_log "ERROR: cannot hash backup for $path"; return 1;
        }
        [ "$bsha" = "$sha" ] || {
            dbl_log "ERROR: backup verification failed for $path"; return 1;
        }
        if ! getfattr --absolute-names --dump -m- "$path" \
            > "$DBL_SNAP/$key.xattr" 2>/dev/null ||
           [ ! -f "$DBL_SNAP/$key.xattr" ]; then
            rm -f "$DBL_SNAP/$key.xattr" 2>/dev/null || true
            dbl_log "ERROR: cannot enumerate xattrs for $path"
            return 1
        fi
        {
            printf 'mode=%s\nuid=%s\ngid=%s\nsha=%s\n' \
                "$mode" "$uid" "$gid" "$sha"
        } > "$DBL_SNAP/$key.meta.$$" 2>/dev/null || return 1
        mv -f "$DBL_SNAP/$key.meta.$$" "$DBL_SNAP/$key.meta" || return 1
        printf 'file\n' > "$DBL_SNAP/$key.kind.$$" || return 1
        mv -f "$DBL_SNAP/$key.kind.$$" "$DBL_SNAP/$key.kind" || return 1
        dbl_log "snapshot saved $path mode=$mode uid=$uid gid=$gid sha=$sha"
    else
        printf 'absent\n' > "$DBL_SNAP/$key.kind.$$" || return 1
        mv -f "$DBL_SNAP/$key.kind.$$" "$DBL_SNAP/$key.kind" || return 1
        dbl_log "snapshot recorded absent $path"
    fi
    return 0
}

dbl_snap_clear_key() {
    key=$1
    rm -f "$DBL_SNAP/$key.kind" "$DBL_SNAP/$key.orig" \
          "$DBL_SNAP/$key.meta" "$DBL_SNAP/$key.xattr" \
          "$DBL_SNAP/$key.xattr.restore."* \
          "$DBL_SNAP/$key.wantnames."* "$DBL_SNAP/$key.wantattrs."* \
          "$DBL_SNAP/$key.curnames."* "$DBL_SNAP/$key.curattrs."* \
          "$DBL_SNAP/$key.curdump."* "$DBL_SNAP/$key.finaldump."* \
          "$DBL_SNAP/$key.finalattrs."* \
          "$DBL_SNAP/$key.applied" "$DBL_SNAP/$key.applied."* \
          "$DBL_SNAP/$key.meta."* "$DBL_SNAP/$key.kind."* 2>/dev/null || true
}

dbl_ensure_dir() {
    dir=$1
    if [ -d "$dir" ]; then
        # If another debloat plugin created this shared drop-in directory,
        # track it here too so whichever plugin restores last can remove it.
        if [ -f "$DBL_STATE_BASE/.created-dirs" ] &&
           grep -Fqx -- "$dir" "$DBL_STATE_BASE/.created-dirs" 2>/dev/null; then
            mkdir -p "$DBL_STATE" 2>/dev/null || return 1
            touch "$DBL_STATE/dirs" 2>/dev/null || return 1
            grep -Fqx -- "$dir" "$DBL_STATE/dirs" 2>/dev/null ||
                printf '%s\n' "$dir" >> "$DBL_STATE/dirs" || return 1
        fi
        return 0
    fi
    [ -e "$dir" ] && { dbl_log "ERROR: dir path is not a directory: $dir"; return 1; }
    mkdir -p "$DBL_STATE" "$DBL_STATE_BASE" 2>/dev/null || return 1
    touch "$DBL_STATE/dirs" 2>/dev/null || return 1
    if ! grep -Fqx -- "$dir" "$DBL_STATE/dirs" 2>/dev/null; then
        printf '%s\n' "$dir" >> "$DBL_STATE/dirs" || return 1
    fi
    touch "$DBL_STATE_BASE/.created-dirs" 2>/dev/null || true
    if ! grep -Fqx -- "$dir" "$DBL_STATE_BASE/.created-dirs" 2>/dev/null; then
        printf '%s\n' "$dir" >> "$DBL_STATE_BASE/.created-dirs" 2>/dev/null || true
    fi
    mkdir -p "$dir" 2>/dev/null || {
        dbl_log "ERROR: cannot create directory $dir"; return 1;
    }
    return 0
}

dbl_restore_dirs() {
    [ -f "$DBL_STATE/dirs" ] || return 0
    while IFS= read -r dir; do
        [ -n "$dir" ] || continue
        if rmdir "$dir" 2>/dev/null; then
            if [ -f "$DBL_STATE_BASE/.created-dirs" ]; then
                grep -Fvx -- "$dir" "$DBL_STATE_BASE/.created-dirs" \
                    > "$DBL_STATE_BASE/.created-dirs.$$" 2>/dev/null || true
                mv -f "$DBL_STATE_BASE/.created-dirs.$$" \
                    "$DBL_STATE_BASE/.created-dirs" 2>/dev/null || true
            fi
        fi
    done < "$DBL_STATE/dirs"
    rm -f "$DBL_STATE/dirs" 2>/dev/null || true
    if [ -f "$DBL_STATE_BASE/.created-dirs" ] &&
       [ ! -s "$DBL_STATE_BASE/.created-dirs" ]; then
        rm -f "$DBL_STATE_BASE/.created-dirs" 2>/dev/null || true
    fi
    return 0
}

dbl_verify_applied() {
    # dbl_verify_applied KEY PATH KIND MODE_IF_ABSENT UID_IF_ABSENT GID_IF_ABSENT
    # Repair and verify mode/uid/gid (and, for snapshotted files, the exact
    # xattr set) on a target whose bytes already match the source, so a retry
    # certifies only a fully applied file. Failures are reported, never
    # swallowed.
    key=$1
    path=$2
    kind=$3
    mode_abs=$4
    uid_abs=$5
    gid_abs=$6
    if [ "$kind" = file ]; then
        mode=$(dbl_meta_get "$key" mode)
        uid=$(dbl_meta_get "$key" uid)
        gid=$(dbl_meta_get "$key" gid)
        [ -n "$mode" ] && [ -n "$uid" ] && [ -n "$gid" ] || {
            dbl_log "ERROR: corrupt snapshot meta for $key"
            return 1
        }
    else
        mode=$mode_abs; uid=$uid_abs; gid=$gid_abs
    fi
    stat_out=$(stat -c '%a %u %g' "$path" 2>/dev/null) || {
        dbl_log "ERROR: stat failed for $path"
        return 1
    }
    set -- $stat_out
    [ "$#" -eq 3 ] || { dbl_log "ERROR: stat parse failed for $path"; return 1; }
    if [ "$1" != "$mode" ] || [ "$2" != "$uid" ] || [ "$3" != "$gid" ]; then
        dbl_begin_rw || return 1
        if [ "$1" != "$mode" ]; then
            chmod "$mode" "$path" 2>/dev/null || {
                dbl_log "ERROR: chmod repair failed for $path"
                return 1
            }
        fi
        if [ "$2" != "$uid" ] || [ "$3" != "$gid" ]; then
            chown "$uid:$gid" "$path" 2>/dev/null || {
                dbl_log "ERROR: chown $uid:$gid failed for $path"
                return 1
            }
        fi
        stat_out=$(stat -c '%a %u %g' "$path" 2>/dev/null) || {
            dbl_log "ERROR: stat failed for $path"
            return 1
        }
        set -- $stat_out
        [ "$#" -eq 3 ] || { dbl_log "ERROR: stat parse failed for $path"; return 1; }
        [ "$1" = "$mode" ] || {
            dbl_log "ERROR: mode repair unverified for $path"
            return 1
        }
        [ "$2" = "$uid" ] && [ "$3" = "$gid" ] || {
            dbl_log "ERROR: ownership repair unverified for $path"
            return 1
        }
    fi
    if [ "$kind" = file ]; then
        dbl_restore_xattrs "$key" "$path" || return 1
    fi
    return 0
}

dbl_write_applied_marker() {
    # dbl_write_applied_marker KEY VALUE
    # Per-file marker writes are staged and renamed so an interrupted write
    # cannot truncate the previous applied identity.
    key=$1
    value=$2
    tmp="$DBL_SNAP/$key.applied.$$"
    rm -f "$tmp" 2>/dev/null || true
    if ! printf '%s\n' "$value" > "$tmp" 2>/dev/null; then
        rm -f "$tmp" 2>/dev/null || true
        dbl_log "ERROR: cannot stage applied marker for $key"
        return 1
    fi
    sync 2>/dev/null || true
    if ! mv -f "$tmp" "$DBL_SNAP/$key.applied" 2>/dev/null; then
        rm -f "$tmp" 2>/dev/null || true
        dbl_log "ERROR: cannot commit applied marker for $key"
        return 1
    fi
    sync 2>/dev/null || true
    return 0
}

dbl_apply_file() {
    # dbl_apply_file KEY PATH SOURCE_FILE MODE_IF_ABSENT UID_IF_ABSENT GID_IF_ABSENT
    key=$1
    path=$2
    src=$3
    mode_abs=$4
    uid_abs=$5
    gid_abs=$6
    dbl_begin_rw || return 1
    [ -f "$src" ] || { dbl_log "ERROR: source missing for $path: $src"; return 1; }
    srchash=$(dbl_sha_file "$src") || {
        dbl_log "ERROR: cannot hash source $src"; return 1;
    }
    if [ -f "$DBL_SNAP/$key.kind" ]; then
        kind=$(cat "$DBL_SNAP/$key.kind" 2>/dev/null)
        if [ "$kind" = file ]; then
            origsha=$(dbl_meta_get "$key" sha)
            [ -n "$origsha" ] || { dbl_log "ERROR: corrupt snapshot meta for $key"; return 1; }
        elif [ "$kind" = absent ]; then
            origsha=absent
        else
            dbl_log "ERROR: corrupt snapshot kind for $key"
            return 1
        fi
    else
        if [ -e "$path" ] || [ -L "$path" ]; then
            # Only used for pre-existing originals; drop-ins call
            # dbl_apply_new_dropin which refuses foreign files.
            dbl_snap_ensure "$key" "$path" || return 1
        else
            dbl_snap_ensure "$key" "$path" || return 1
        fi
        kind=$(cat "$DBL_SNAP/$key.kind" 2>/dev/null)
        if [ "$kind" = file ]; then
            origsha=$(dbl_meta_get "$key" sha)
        else
            origsha=absent
        fi
    fi
    cur=$(dbl_current_sha "$path") || {
        dbl_log "ERROR: cannot hash current target $path"; return 1;
    }
    applied=""
    [ -f "$DBL_SNAP/$key.applied" ] &&
        applied=$(cat "$DBL_SNAP/$key.applied" 2>/dev/null)
    if [ "$kind" = file ] && [ "$cur" = "$origsha" ]; then
        :    # stock bytes in place; apply below
    elif [ -n "$applied" ] && [ "$cur" = "$applied" ]; then
        if [ "$applied" = "$srchash" ]; then
            # This exact source is already applied; re-verify mode/uid/gid and
            # xattrs so a retry cannot certify a partially restored target.
            dbl_verify_applied "$key" "$path" "$kind" \
                "$mode_abs" "$uid_abs" "$gid_abs" || return 1
            return 0
        fi
        :    # older payload still in place (package upgrade); re-apply below
    elif [ "$cur" = "$srchash" ]; then
        # Bytes already match the source (interrupted-apply retry): repair and
        # verify mode/uid/gid and xattrs before writing the applied marker.
        dbl_verify_applied "$key" "$path" "$kind" \
            "$mode_abs" "$uid_abs" "$gid_abs" || return 1
        dbl_write_applied_marker "$key" "$srchash" || return 1
        return 0
    elif [ "$kind" = absent ] && [ "$cur" = absent ]; then
        :
    else
        dbl_log "ERROR: target changed unexpectedly: $path (got $cur)"
        return 1
    fi
    if [ "$kind" = file ]; then
        mode=$(dbl_meta_get "$key" mode)
        uid=$(dbl_meta_get "$key" uid)
        gid=$(dbl_meta_get "$key" gid)
    else
        mode=$mode_abs; uid=$uid_abs; gid=$gid_abs
    fi
    parent=${path%/*}
    dbl_ensure_dir "$parent" || return 1
    tmp="$path.debloat-tmp.$$"
    rm -f "$tmp" 2>/dev/null || true
    cp "$src" "$tmp" 2>/dev/null || {
        rm -f "$tmp" 2>/dev/null; dbl_log "ERROR: cannot stage $path"; return 1;
    }
    chmod "$mode" "$tmp" 2>/dev/null || {
        rm -f "$tmp" 2>/dev/null; dbl_log "ERROR: chmod failed for $path"; return 1;
    }
    chown "$uid:$gid" "$tmp" 2>/dev/null || {
        rm -f "$tmp" 2>/dev/null
        dbl_log "ERROR: chown $uid:$gid failed for $path"
        return 1
    }
    mv -f "$tmp" "$path" 2>/dev/null || {
        rm -f "$tmp" 2>/dev/null; dbl_log "ERROR: rename failed for $path"; return 1;
    }
    got=$(dbl_sha_file "$path") || {
        dbl_log "ERROR: cannot hash applied $path"; return 1;
    }
    [ "$got" = "$srchash" ] || {
        dbl_log "ERROR: applied hash mismatch for $path (want $srchash got $got)"
        return 1
    }
    dbl_verify_applied "$key" "$path" "$kind" \
        "$mode_abs" "$uid_abs" "$gid_abs" || return 1
    dbl_write_applied_marker "$key" "$got" || return 1
    dbl_log "applied $path sha=$got"
    return 0
}

dbl_apply_new_dropin() {
    # dbl_apply_new_dropin KEY DEST SOURCE_FILE
    # Refuses a pre-existing foreign file; creates parent directories tracked
    # for exact removal on disable.
    key=$1
    dest=$2
    src=$3
    [ -f "$src" ] || { dbl_log "ERROR: source missing: $src"; return 1; }
    srchash=$(dbl_sha_file "$src") || return 1
    if [ ! -f "$DBL_SNAP/$key.kind" ]; then
        if [ -e "$dest" ] || [ -L "$dest" ]; then
            cur=$(dbl_current_sha "$dest" 2>/dev/null || true)
            dbl_log "ERROR: drop-in destination already exists: $dest ($cur)"
            return 1
        fi
    fi
    dbl_begin_rw || return 1
    dbl_ensure_dir "${dest%/*}" || return 1
    if [ ! -f "$DBL_SNAP/$key.kind" ]; then
        dbl_snap_ensure "$key" "$dest" || return 1
    fi
    dbl_apply_file "$key" "$dest" "$src" 644 0 0
}

dbl_restore_one() {
    # dbl_restore_one KEY PATH
    key=$1
    path=$2
    [ -f "$DBL_SNAP/$key.kind" ] || return 0
    kind=$(cat "$DBL_SNAP/$key.kind" 2>/dev/null) || return 1
    cur=$(dbl_current_sha "$path") || return 1
    applied=""
    [ -f "$DBL_SNAP/$key.applied" ] &&
        applied=$(cat "$DBL_SNAP/$key.applied" 2>/dev/null)
    if [ "$kind" = file ]; then
        origsha=$(dbl_meta_get "$key" sha)
        [ -n "$origsha" ] || { dbl_log "ERROR: snapshot meta missing for $key"; return 1; }
        [ -f "$DBL_SNAP/$key.orig" ] || {
            dbl_log "ERROR: snapshot bytes missing for $key"; return 1;
        }
        bsha=$(dbl_sha_file "$DBL_SNAP/$key.orig") || return 1
        [ "$bsha" = "$origsha" ] || {
            dbl_log "ERROR: snapshot backup corrupt for $key"; return 1;
        }
        if [ "$cur" != "$origsha" ] && [ "$cur" != "$applied" ]; then
            dbl_log "ERROR: refusing to restore changed target $path (got $cur)"
            return 1
        fi
        mode=$(dbl_meta_get "$key" mode)
        uid=$(dbl_meta_get "$key" uid)
        gid=$(dbl_meta_get "$key" gid)
        dbl_begin_rw || return 1
        dbl_ensure_dir "${path%/*}" || return 1
        tmp="$path.debloat-tmp.$$"
        rm -f "$tmp" 2>/dev/null || true
        cp "$DBL_SNAP/$key.orig" "$tmp" 2>/dev/null || {
            rm -f "$tmp" 2>/dev/null; dbl_log "ERROR: cannot stage restore $path"; return 1;
        }
        chmod "$mode" "$tmp" 2>/dev/null || { rm -f "$tmp"; return 1; }
        chown "$uid:$gid" "$tmp" 2>/dev/null || {
            rm -f "$tmp" 2>/dev/null
            dbl_log "ERROR: chown restore failed for $path"
            return 1
        }
        mv -f "$tmp" "$path" 2>/dev/null || { rm -f "$tmp"; return 1; }
        dbl_restore_xattrs "$key" "$path" || return 1
        stat_out=$(stat -c '%a %u %g' "$path" 2>/dev/null) || {
            dbl_log "ERROR: stat failed after restore for $path"
            return 1
        }
        set -- $stat_out
        [ "$#" -eq 3 ] || {
            dbl_log "ERROR: stat parse failed after restore for $path"
            return 1
        }
        [ "$1" = "$mode" ] && [ "$2" = "$uid" ] && [ "$3" = "$gid" ] || {
            dbl_log "ERROR: restored metadata mismatch for $path"
            return 1
        }
        got=$(dbl_sha_file "$path") || return 1
        [ "$got" = "$origsha" ] || {
            dbl_log "ERROR: restored hash mismatch $path want=$origsha got=$got"
            return 1;
        }
        dbl_log "restored original $path sha=$got"
    elif [ "$kind" = absent ]; then
        if [ "$cur" != absent ]; then
            if [ -n "$applied" ] && [ "$cur" != "$applied" ]; then
                dbl_log "ERROR: refusing to remove changed target $path"
                return 1
            fi
            dbl_begin_rw || return 1
            rm -f "$path" 2>/dev/null || return 1
            dbl_log "removed package-created $path"
        fi
    else
        dbl_log "ERROR: corrupt snapshot kind for $key"
        return 1
    fi
    dbl_snap_clear_key "$key"
    return 0
}

dbl_payload_id() {
    # dbl_payload_id PKG_DIR — print one hash identifying every regular file
    # in the installed package tree (the helper script included). An upgrade
    # that changes any payload byte must re-apply instead of certifying the
    # previous payload. Enumeration or hashing failures abort, never pass.
    pkg_dir=$1
    [ -d "$pkg_dir" ] || return 1
    mkdir -p "$DBL_STATE" 2>/dev/null || return 1
    list="$DBL_STATE/.payload-files.$$"
    sums="$DBL_STATE/.payload-sums.$$"
    rm -f "$list" "$sums" 2>/dev/null || true
    if ! find "$pkg_dir" -type f -print > "$list" 2>/dev/null; then
        rm -f "$list" "$sums" 2>/dev/null || true
        return 1
    fi
    if ! LC_ALL=C sort "$list" -o "$list" 2>/dev/null; then
        rm -f "$list" "$sums" 2>/dev/null || true
        return 1
    fi
    if ! : > "$sums" 2>/dev/null; then
        rm -f "$list" "$sums" 2>/dev/null || true
        return 1
    fi
    while IFS= read -r f; do
        [ -n "$f" ] || continue
        if ! sha256sum "$f" >> "$sums" 2>/dev/null; then
            rm -f "$list" "$sums" 2>/dev/null || true
            return 1
        fi
    done < "$list"
    rm -f "$list" 2>/dev/null || true
    if [ ! -s "$sums" ]; then
        rm -f "$sums" 2>/dev/null || true
        return 1
    fi
    out=$(sha256sum "$sums" 2>/dev/null | cut -d' ' -f1)
    rm -f "$sums" 2>/dev/null || true
    case "$out" in
        ????????????????????????????????????????????????????????????????) ;;
        *) return 1 ;;
    esac
    case "$out" in
        *[!0-9a-f]*) return 1 ;;
    esac
    printf '%s\n' "$out"
}

dbl_payload_matches() {
    # dbl_payload_matches PKG_DIR — true only when the recorded payload
    # identity matches the currently installed package tree. Missing or
    # unreadable stamps and hashing failures all report "changed" so the
    # caller re-applies instead of certifying stale state.
    pkg_dir=$1
    [ -f "$DBL_STATE/applied" ] || return 1
    [ -f "$DBL_STATE/payload" ] || return 1
    stored=$(cat "$DBL_STATE/payload" 2>/dev/null)
    [ -n "$stored" ] || return 1
    cur=$(dbl_payload_id "$pkg_dir") || return 1
    [ "$stored" = "$cur" ]
}

dbl_mark_applied() {
    # dbl_mark_applied [PKG_DIR]
    # The applied marker is the commit point and is written last, after every
    # target verified. With PKG_DIR it also records the payload identity so an
    # upgraded package re-applies instead of returning early on the marker.
    # Drop any previous marker first: if stamping the new payload fails, the
    # old marker must not keep certifying the new targets.
    pkg_dir=${1:-}
    mkdir -p "$DBL_STATE" 2>/dev/null || return 1
    rm -f "$DBL_STATE/applied" 2>/dev/null || true
    if [ -n "$pkg_dir" ]; then
        id=$(dbl_payload_id "$pkg_dir") || {
            dbl_log "ERROR: cannot hash package payload for identity stamp"
            return 1
        }
        tmp="$DBL_STATE/payload.$$"
        rm -f "$tmp" 2>/dev/null || true
        if ! printf '%s\n' "$id" > "$tmp" 2>/dev/null ||
           ! mv -f "$tmp" "$DBL_STATE/payload" 2>/dev/null; then
            rm -f "$tmp" 2>/dev/null || true
            dbl_log "ERROR: cannot write payload identity stamp"
            return 1
        fi
    fi
    tmp="$DBL_STATE/applied.$$"
    rm -f "$tmp" 2>/dev/null || true
    if ! : > "$tmp" 2>/dev/null; then
        rm -f "$tmp" 2>/dev/null || true
        dbl_log "ERROR: cannot stage applied marker"
        return 1
    fi
    sync 2>/dev/null || true
    if ! mv -f "$tmp" "$DBL_STATE/applied" 2>/dev/null; then
        rm -f "$tmp" 2>/dev/null || true
        dbl_log "ERROR: cannot commit applied marker"
        return 1
    fi
    sync 2>/dev/null || true
    dbl_log "plugin applied"
    return 0
}

dbl_clear_applied() {
    sync 2>/dev/null || true
    rm -f "$DBL_STATE/applied" 2>/dev/null || true
    rm -f "$DBL_STATE/payload" 2>/dev/null || true
    rm -rf "$DBL_STATE/work" 2>/dev/null || true
}

dbl_copy_runtime_helper() {
    # Keep a runtime copy so uninstall cleanup can restore after the package
    # payload has been removed. The restore copy only needs the snapshot data
    # and the shared library from tweaks-core.
    self=$1
    mkdir -p "$DBL_STATE" 2>/dev/null || return 1
    rm -f "$DBL_STATE/apply.sh" 2>/dev/null || true
    cp "$self" "$DBL_STATE/apply.sh" 2>/dev/null || return 1
    chmod 755 "$DBL_STATE/apply.sh" 2>/dev/null || return 1
    if [ -n "$DBL_STATE_BASE" ]; then
        :
    fi
    return 0
}

dbl_work_file() {
    name=$1
    mkdir -p "$DBL_STATE/work" 2>/dev/null || return 1
    printf '%s\n' "$DBL_STATE/work/$name"
}

dbl_daemon_reload() {
    systemctl_bin=${DEBLOAT_SYSTEMCTL:-}
    if [ -z "$systemctl_bin" ] && [ -z "$DBL_ROOT" ] && [ -x /bin/systemctl ]; then
        systemctl_bin=/bin/systemctl
    fi
    [ -n "$systemctl_bin" ] && [ -x "$systemctl_bin" ] || return 0
    if "$systemctl_bin" daemon-reload >/dev/null 2>&1; then
        dbl_log "systemctl daemon-reload ok"
    else
        dbl_log "WARN: systemctl daemon-reload failed"
    fi
    return 0
}
