use super::{InterfaceSample, NetworkSample, rate, wide_string};
use std::collections::HashMap;
use std::ptr::null_mut;
use std::time::Instant;
use windows_sys::Win32::NetworkManagement::{
    IpHelper::{
        FreeMibTable, GetIfEntry2, GetIfTable2, GetIfTable2Ex, IF_TYPE_SOFTWARE_LOOPBACK,
        IF_TYPE_TUNNEL, MIB_IF_ROW2, MIB_IF_TABLE2, MibIfTableNormalWithoutStatistics,
    },
    Ndis::IfOperStatusUp,
};

#[derive(Default)]
pub(super) struct Network {
    // Interface indices can change. Keep the previous 64-bit counters by LUID.
    previous: HashMap<u64, (u64, u64)>,
    last: Option<Instant>,
}

impl Network {
    pub(super) fn sample(&mut self) -> NetworkSample {
        let mut result = NetworkSample::default();
        let Some(table) = InterfaceTable::get() else {
            return result;
        };
        let now = Instant::now();
        let seconds = self
            .last
            .replace(now)
            .map_or(0.0, |t| (now - t).as_secs_f64());
        let rows = table.rows();
        // Skip VPNs, virtual switches and filter drivers when a hardware NIC is
        // present. Counting both a VPN and its underlying adapter doubles I/O.
        // A VM with no physical NIC still needs the virtual adapter, however.
        let physical = rows.iter().any(|row| active(row) && hardware(row));
        let mut next = HashMap::with_capacity(self.previous.len());
        let mut complete = seconds > 0.0;
        for interface in rows
            .iter()
            .filter(|r| active(r) && (!physical || hardware(r)))
        {
            // Ask the network stack for statistics only on selected adapters.
            // A full statistics query also walks every disconnected or virtual
            // adapter, which can dominate the time spent collecting network I/O.
            let mut row = MIB_IF_ROW2 {
                InterfaceLuid: interface.InterfaceLuid,
                ..Default::default()
            };
            // SAFETY: GetIfEntry2 accepts a writable row initialized by LUID.
            if unsafe { GetIfEntry2(&mut row) } != 0 || !active(&row) {
                complete = false;
                continue;
            }
            // SAFETY: Value is the full 64-bit representation of this NET_LUID.
            let id = unsafe { row.InterfaceLuid.Value };
            let (received, sent) = (row.InOctets, row.OutOctets);
            let rates = deltas(self.previous.get(&id).copied(), (received, sent), seconds);
            complete &= rates.is_some();
            let (down_bps, up_bps) = rates.unwrap_or_default();
            result.down_bps = result.down_bps.saturating_add(down_bps);
            result.up_bps = result.up_bps.saturating_add(up_bps);
            result.received = result.received.saturating_add(received);
            result.sent = result.sent.saturating_add(sent);
            result.interfaces.push(InterfaceSample {
                name: wide_string(&row.Alias),
                description: wide_string(&row.Description),
                valid: rates.is_some(),
                down_bps,
                up_bps,
                received,
                sent,
            });
            next.insert(id, (received, sent));
        }
        result.valid = complete && !next.is_empty();
        self.previous = next;
        result
    }
}

fn deltas(old: Option<(u64, u64)>, now: (u64, u64), seconds: f64) -> Option<(u64, u64)> {
    let (down, up) = old?;
    (seconds > 0.0 && now.0 >= down && now.1 >= up)
        .then(|| (rate(now.0, down, seconds), rate(now.1, up, seconds)))
}

fn active(row: &MIB_IF_ROW2) -> bool {
    // netioapi.h: InterfaceAndOperStatusFlags bit 1 = FilterInterface.
    row.OperStatus == IfOperStatusUp
        && row.InterfaceAndOperStatusFlags._bitfield & 2 == 0
        && !matches!(row.Type, IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL)
}

fn hardware(row: &MIB_IF_ROW2) -> bool {
    row.InterfaceAndOperStatusFlags._bitfield & 1 != 0
}

struct InterfaceTable(*mut MIB_IF_TABLE2);

impl InterfaceTable {
    fn get() -> Option<Self> {
        let mut ptr = null_mut();
        // SAFETY: On success Windows returns an allocation owned by this object.
        // The slower fallback works before Windows 10 version 1703.
        let ok = unsafe {
            GetIfTable2Ex(MibIfTableNormalWithoutStatistics, &mut ptr) == 0
                || GetIfTable2(&mut ptr) == 0
        };
        if ok && !ptr.is_null() {
            Some(Self(ptr))
        } else {
            None
        }
    }

    fn rows(&self) -> &[MIB_IF_ROW2] {
        // SAFETY: MIB_IF_TABLE2 has a trailing flexible array. GetIfTable2
        // guarantees NumEntries consecutive records, valid until FreeMibTable.
        unsafe {
            let first = (&raw const (*self.0).Table).cast::<MIB_IF_ROW2>();
            std::slice::from_raw_parts(first, (*self.0).NumEntries as usize)
        }
    }
}

impl Drop for InterfaceTable {
    fn drop(&mut self) {
        // SAFETY: We own the only reference to the GetIfTable2 allocation.
        unsafe { FreeMibTable(self.0.cast()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::NetworkManagement::IpHelper::IF_TYPE_ETHERNET_CSMACD;

    #[test]
    fn interface_baseline_reset_and_idle_are_distinct() {
        assert_eq!(deltas(None, (100, 200), 1.0), None);
        assert_eq!(deltas(Some((100, 200)), (90, 200), 1.0), None);
        assert_eq!(deltas(Some((100, 200)), (100, 200), 0.0), None);
        assert_eq!(deltas(Some((100, 200)), (100, 200), 0.5), Some((0, 0)));
        assert_eq!(deltas(Some((100, 200)), (115, 210), 0.5), Some((30, 20)));
    }

    #[test]
    fn loopback_tunnels_and_filters_are_not_network_adapters() {
        let mut row = MIB_IF_ROW2 {
            OperStatus: IfOperStatusUp,
            Type: IF_TYPE_ETHERNET_CSMACD,
            ..Default::default()
        };
        assert!(active(&row) && !hardware(&row));
        row.InterfaceAndOperStatusFlags._bitfield = 1;
        assert!(active(&row) && hardware(&row));
        row.InterfaceAndOperStatusFlags._bitfield = 3;
        assert!(!active(&row));
        row.InterfaceAndOperStatusFlags._bitfield = 0;
        for kind in [IF_TYPE_TUNNEL, IF_TYPE_SOFTWARE_LOOPBACK] {
            row.Type = kind;
            assert!(!active(&row));
        }
    }
}
