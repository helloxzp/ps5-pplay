//! Charge of Bluetooth pads that GameController can't read (BluetoothBattery.swift). An Xbox
//! pad over Bluetooth reports level 0 and an unknown state there, but it serves the standard
//! GATT Battery Service (0x180F, characteristic 0x2A19), which macOS lets any app read from a pad
//! it already holds connected. Only a level comes through: no charging state.

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_bluetooth::{
    CBCentralManager, CBCentralManagerDelegate, CBCharacteristic, CBManagerState, CBPeripheral, CBPeripheralDelegate,
    CBPeripheralState, CBService, CBUUID,
};
use objc2_foundation::{NSArray, NSError, NSString};

thread_local! {
    /// Charge 0...1 by the peripheral's name, which GameController shares as `vendorName`.
    static LEVELS: RefCell<HashMap<String, f32>> = RefCell::new(HashMap::new());
    /// Made on first use: making the manager is what asks for Bluetooth permission. The pads of
    /// the last poll are held: CoreBluetooth cancels a connect to a peripheral nobody holds.
    static CENTRAL: RefCell<Option<Central>> = const { RefCell::new(None) };
}

/// The manager, its delegate, and the pads of the last poll.
type Central = (Retained<CBCentralManager>, Retained<Reader>, Vec<Retained<CBPeripheral>>);

/// The charge read for the pad named `name`, if any. Main thread.
pub fn level(name: &str) -> Option<f32> {
    LEVELS.with_borrow(|l| l.get(name).copied())
}

fn uuid(s: &str) -> Retained<CBUUID> {
    // SAFETY: a valid 16-bit UUID string.
    unsafe { CBUUID::UUIDWithString(&NSString::from_str(s)) }
}

/// Reads every connected pad's charge again; call it on a slow timer. Main thread.
pub fn poll(mtm: MainThreadMarker) {
    let made = CENTRAL.with_borrow(|c| c.is_some());
    if !made {
        let reader: Retained<Reader> = {
            let alloc = Reader::alloc(mtm).set_ivars(());
            // SAFETY: NSObject's initialiser.
            unsafe { msg_send![super(alloc), init] }
        };
        // SAFETY: the delegate lives as long as the manager (`CENTRAL`); no queue is the main one.
        let central = unsafe {
            CBCentralManager::initWithDelegate_queue(CBCentralManager::alloc(), Some(ProtocolObject::from_ref(&*reader)), None)
        };
        CENTRAL.set(Some((central, reader, Vec::new())));
        // Polled again once it is on (`centralManagerDidUpdateState:`).
        return;
    }
    CENTRAL.with_borrow_mut(|slot| {
        let Some((central, reader, pads)) = slot else { return };
        // SAFETY: CoreBluetooth on the queue it calls back on (main).
        unsafe {
            if central.state() != CBManagerState::PoweredOn {
                return;
            }
            let services = NSArray::from_retained_slice(&[uuid("180F")]);
            *pads = central.retrieveConnectedPeripheralsWithServices(&services).to_vec();
            for p in pads.iter() {
                p.setDelegate(Some(ProtocolObject::from_ref(&**reader)));
                if p.state() == CBPeripheralState::Connected {
                    read(p);
                } else {
                    central.connectPeripheral_options(p, None);
                }
            }
        }
    });
}

/// The level characteristic read, or found first.
fn read(p: &CBPeripheral) {
    // SAFETY: CoreBluetooth on its queue.
    unsafe {
        let service = p.services().and_then(|s| s.iter().find(|s| s.UUID() == uuid("180F")));
        let level = service.as_ref().and_then(|s| s.characteristics()).and_then(|c| c.iter().find(|c| c.UUID() == uuid("2A19")));
        match level {
            Some(c) => p.readValueForCharacteristic(&c),
            None => p.discoverServices(Some(&NSArray::from_retained_slice(&[uuid("180F")]))),
        }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "RPBluetoothBattery"]
    struct Reader;

    // SAFETY: no requirements.
    unsafe impl NSObjectProtocol for Reader {}

    // SAFETY: the signatures match CBCentralManagerDelegate's; every call comes on the main queue.
    unsafe impl CBCentralManagerDelegate for Reader {
        #[unsafe(method(centralManagerDidUpdateState:))]
        fn did_update_state(&self, _central: &CBCentralManager) {
            poll(self.mtm());
        }

        #[unsafe(method(centralManager:didConnectPeripheral:))]
        fn did_connect(&self, _central: &CBCentralManager, peripheral: &CBPeripheral) {
            read(peripheral);
        }
    }

    // SAFETY: the signatures match CBPeripheralDelegate's.
    unsafe impl CBPeripheralDelegate for Reader {
        #[unsafe(method(peripheral:didDiscoverServices:))]
        fn did_discover_services(&self, p: &CBPeripheral, _error: Option<&NSError>) {
            // SAFETY: CoreBluetooth on its queue.
            unsafe {
                for s in p.services().into_iter().flatten() {
                    p.discoverCharacteristics_forService(Some(&NSArray::from_retained_slice(&[uuid("2A19")])), &s);
                }
            }
        }

        #[unsafe(method(peripheral:didDiscoverCharacteristicsForService:error:))]
        fn did_discover_characteristics(&self, p: &CBPeripheral, s: &CBService, _error: Option<&NSError>) {
            // SAFETY: CoreBluetooth on its queue.
            unsafe {
                for c in s.characteristics().into_iter().flatten() {
                    p.readValueForCharacteristic(&c);
                }
            }
        }

        #[unsafe(method(peripheral:didUpdateValueForCharacteristic:error:))]
        fn did_update_value(&self, p: &CBPeripheral, c: &CBCharacteristic, _error: Option<&NSError>) {
            // SAFETY: CoreBluetooth on its queue.
            let (name, value) = unsafe { (p.name(), c.value()) };
            let (Some(name), Some(byte)) = (name, value.and_then(|v| v.to_vec().first().copied())) else { return };
            if byte <= 100 {
                LEVELS.with_borrow_mut(|l| l.insert(name.to_string(), f32::from(byte) / 100.0));
            }
        }
    }
);
