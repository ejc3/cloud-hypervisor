// Copyright 2020 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0

use kvm_ioctls::DeviceFd;

use crate::arch::aarch64::gic::{Error, Result};
use crate::device::HypervisorDeviceError;
use crate::kvm::kvm_bindings::{
    KVM_DEV_ARM_VGIC_GRP_DIST_REGS, KVM_DEV_ARM_VGIC_GRP_LEVEL_INFO, KVM_DEV_ARM_VGIC_GRP_NR_IRQS,
    KVM_DEV_ARM_VGIC_LINE_LEVEL_INFO_SHIFT, KVM_DEV_ARM_VGIC_V3_MPIDR_SHIFT,
    VGIC_LEVEL_INFO_LINE_LEVEL, kvm_device_attr,
};

/*
 Distributor registers as detailed at page 456 from
 https://developer.arm.com/documentation/ihi0069/c/?lang=en.
 Address offsets are relative to the Distributor base address defined
by the system memory map. Unless otherwise stated in the register description,
all GIC registers are 32-bits wide.
 */
const GICD_CTLR: u32 = 0x0;
const GICD_STATUSR: u32 = 0x0010;
const GICD_IGROUPR: u32 = 0x0080;
const GICD_ISENABLER: u32 = 0x0100;
const GICD_ICENABLER: u32 = 0x0180;
const GICD_ISPENDR: u32 = 0x0200;
const GICD_ICPENDR: u32 = 0x0280;
const GICD_ISACTIVER: u32 = 0x0300;
const GICD_ICACTIVER: u32 = 0x0380;
const GICD_IPRIORITYR: u32 = 0x0400;
const GICD_ICFGR: u32 = 0x0C00;
const GICD_IROUTER: u32 = 0x6000;

/// This is how we represent the registers of the vgic's distributor.
/// Some of the distributor register )(i.e GICD_STATUSR) are simple
/// registers (i.e they are associated to a 32 bit value).
/// However, there are other registers that have variable lengths since
/// they dedicate some of the 32 bits to some specific interrupt. So, their length
/// depends on the number of interrupts (i.e the ones that are represented as GICD_REG<n>)
/// in the documentation mentioned above.
struct DistReg {
    /// Offset from distributor address.
    base: u32,
    /// Bits per interrupt.
    /// Relevant for registers that DO share IRQs.
    bpi: u8,
    /// Length of the register.
    /// Relevant for registers that DO NOT share IRQs.
    length: u16,
}

// All or at least the registers we are interested in are 32 bit, so
// we use a constant for size(u32).
const REG_SIZE: u8 = 4;

// Creates a vgic distributor register.
macro_rules! VGIC_DIST_REG {
    ($base:expr, $bpi:expr, $length:expr) => {
        DistReg {
            base: $base,
            bpi: $bpi,
            length: $length,
        }
    };
}

// List with relevant distributor registers that we will be restoring.
// Order is taken from qemu.
static VGIC_DIST_REGS: &[DistReg] = &[
    VGIC_DIST_REG!(GICD_STATUSR, 0, 4),
    VGIC_DIST_REG!(GICD_ICENABLER, 1, 0),
    VGIC_DIST_REG!(GICD_ISENABLER, 1, 0),
    VGIC_DIST_REG!(GICD_IGROUPR, 1, 0),
    VGIC_DIST_REG!(GICD_IROUTER, 64, 0),
    VGIC_DIST_REG!(GICD_ICFGR, 2, 0),
    VGIC_DIST_REG!(GICD_ICPENDR, 1, 0),
    VGIC_DIST_REG!(GICD_ISPENDR, 1, 0),
    VGIC_DIST_REG!(GICD_ICACTIVER, 1, 0),
    VGIC_DIST_REG!(GICD_ISACTIVER, 1, 0),
    VGIC_DIST_REG!(GICD_IPRIORITYR, 8, 0),
];

fn dist_attr_set(gic: &DeviceFd, offset: u32, val: u32) -> Result<()> {
    let gic_dist_attr = kvm_device_attr {
        group: KVM_DEV_ARM_VGIC_GRP_DIST_REGS,
        attr: offset as u64,
        addr: &raw const val as u64,
        flags: 0,
    };

    gic.set_device_attr(&gic_dist_attr).map_err(|e| {
        Error::SetDeviceAttribute(HypervisorDeviceError::SetDeviceAttribute {
            group: gic_dist_attr.group,
            attr: gic_dist_attr.attr,
            source: e.into(),
        })
    })?;

    Ok(())
}

fn dist_attr_get(gic: &DeviceFd, offset: u32) -> Result<u32> {
    let mut val = 0;

    let mut gic_dist_attr = kvm_device_attr {
        group: KVM_DEV_ARM_VGIC_GRP_DIST_REGS,
        attr: offset as u64,
        addr: &raw mut val as u64,
        flags: 0,
    };

    // SAFETY: gic_dist_attr.addr is safe to write to.
    unsafe { gic.get_device_attr(&mut gic_dist_attr) }.map_err(|e| {
        Error::GetDeviceAttribute(HypervisorDeviceError::GetDeviceAttribute {
            group: gic_dist_attr.group,
            attr: gic_dist_attr.attr,
            source: e.into(),
        })
    })?;

    Ok(val)
}

/// Get the distributor control register.
pub(super) fn read_ctlr(gic: &DeviceFd) -> Result<u32> {
    dist_attr_get(gic, GICD_CTLR)
}

/// Set the distributor control register.
pub(super) fn write_ctlr(gic: &DeviceFd, val: u32) -> Result<()> {
    dist_attr_set(gic, GICD_CTLR, val)
}

fn get_interrupts_num(gic: &DeviceFd) -> Result<u32> {
    let mut num_irq = 0;

    let mut nr_irqs_attr = kvm_device_attr {
        group: KVM_DEV_ARM_VGIC_GRP_NR_IRQS,
        attr: 0,
        addr: &raw mut num_irq as u64,
        flags: 0,
    };
    // SAFETY: nr_irqs_attr.addr is safe to write to.
    unsafe { gic.get_device_attr(&mut nr_irqs_attr) }.map_err(|e| {
        Error::GetDeviceAttribute(HypervisorDeviceError::GetDeviceAttribute {
            group: nr_irqs_attr.group,
            attr: nr_irqs_attr.attr,
            source: e.into(),
        })
    })?;
    Ok(num_irq)
}

fn compute_reg_len(gic: &DeviceFd, reg: &DistReg, base: u32) -> Result<u32> {
    // FIXME:
    // Redefine some GIC constants to avoid the dependency on `layout` crate.
    // This is temporary solution, will be fixed in future refactoring.
    const LAYOUT_IRQ_BASE: u32 = 32;

    let mut end = base;
    let num_irq = get_interrupts_num(gic)?;
    if reg.length > 0 {
        // This is the single type register (i.e one that is not DIST_X<n>) and for which
        // the bpi is 0.
        // Look in the kernel for REGISTER_DESC_WITH_LENGTH.
        end = base + reg.length as u32;
    }
    if reg.bpi > 0 {
        // This is the type of register that takes into account the number of interrupts
        // that the model has. It is also the type of register where
        // a register relates to multiple interrupts.
        end = base + (reg.bpi as u32 * (num_irq - LAYOUT_IRQ_BASE) / 8);
        if !(reg.bpi as u32 * (num_irq - LAYOUT_IRQ_BASE)).is_multiple_of(8) {
            end += REG_SIZE as u32;
        }
    }
    Ok(end)
}

/// The attribute of KVM_DEV_ARM_VGIC_GRP_LEVEL_INFO for the 32 interrupts from `base`. SPIs
/// are reported the same whatever vCPU the MPIDR in `gicr_typer` names, but it must name one.
fn line_level_attr(gicr_typer: u64, base: u32, val: &mut u32) -> kvm_device_attr {
    kvm_device_attr {
        group: KVM_DEV_ARM_VGIC_GRP_LEVEL_INFO,
        attr: (gicr_typer & (0xffff_ffff << KVM_DEV_ARM_VGIC_V3_MPIDR_SHIFT))
            | u64::from(VGIC_LEVEL_INFO_LINE_LEVEL << KVM_DEV_ARM_VGIC_LINE_LEVEL_INFO_SHIFT)
            | u64::from(base),
        addr: &raw mut *val as u64,
        flags: 0,
    }
}

/// Get the input line of every SPI (KVM_DEV_ARM_VGIC_GRP_LEVEL_INFO), one bitmap of 32
/// interrupts per entry from the first SPI. A user read of GICD_ISPENDR returns the latch
/// alone, so without these a level-triggered interrupt that is asserted and not yet
/// acknowledged at the save is not pending after the restore.
pub(super) fn get_spi_line_levels(gic: &DeviceFd, gicr_typer: u64) -> Result<Vec<u32>> {
    const LAYOUT_IRQ_BASE: u32 = 32;
    let num_irq = get_interrupts_num(gic)?;
    let mut levels = Vec::new();
    for base in (LAYOUT_IRQ_BASE..num_irq).step_by(32) {
        let mut val = 0;
        let mut attr = line_level_attr(gicr_typer, base, &mut val);
        // SAFETY: attr.addr is a u32 that outlives the call.
        unsafe { gic.get_device_attr(&mut attr) }.map_err(|e| {
            Error::GetDeviceAttribute(HypervisorDeviceError::GetDeviceAttribute {
                group: attr.group,
                attr: attr.attr,
                source: e.into(),
            })
        })?;
        levels.push(val);
    }
    Ok(levels)
}

/// Set the lines `get_spi_line_levels` read. A state with fewer bitmaps (none, from a build
/// that did not save them) leaves the remaining lines low, as a new VM has them.
pub(super) fn set_spi_line_levels(gic: &DeviceFd, gicr_typer: u64, levels: &[u32]) -> Result<()> {
    const LAYOUT_IRQ_BASE: u32 = 32;
    let num_irq = get_interrupts_num(gic)?;
    for (base, level) in (LAYOUT_IRQ_BASE..num_irq).step_by(32).zip(levels) {
        let mut val = *level;
        let attr = line_level_attr(gicr_typer, base, &mut val);
        gic.set_device_attr(&attr).map_err(|e| {
            Error::SetDeviceAttribute(HypervisorDeviceError::SetDeviceAttribute {
                group: attr.group,
                attr: attr.attr,
                source: e.into(),
            })
        })?;
    }
    Ok(())
}

/// Set distributor registers of the GIC.
pub(super) fn set_dist_regs(gic: &DeviceFd, state: &[u32]) -> Result<()> {
    let mut idx = 0;

    for dreg in VGIC_DIST_REGS {
        let mut base = dreg.base + REG_SIZE as u32 * dreg.bpi as u32;
        let end = compute_reg_len(gic, dreg, base)?;

        while base < end {
            let value = match dreg.base {
                GICD_ICENABLER | GICD_ICACTIVER => !state[idx],
                _ => state[idx],
            };
            dist_attr_set(gic, base, value)?;
            idx += 1;
            base += REG_SIZE as u32;
        }
    }
    Ok(())
}
/// Get distributor registers of the GIC.
pub(super) fn get_dist_regs(gic: &DeviceFd) -> Result<Vec<u32>> {
    let mut state = Vec::new();

    for dreg in VGIC_DIST_REGS {
        let mut base = dreg.base + REG_SIZE as u32 * dreg.bpi as u32;
        let end = compute_reg_len(gic, dreg, base)?;

        while base < end {
            state.push(dist_attr_get(gic, base)?);
            base += REG_SIZE as u32;
        }
    }
    Ok(state)
}
