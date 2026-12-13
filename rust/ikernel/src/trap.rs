// SPDX-License-Identifier: GPL-3.0-or-later

//! ARM64 Darwin register ABI, ported from kernel/trap.h and kernel/trap.cpp.
//! A runner must validate the guest entry before handing a context to this code.

const PLATFORM_CALL: u64 = 0x8000_0000;
const PSTATE_CARRY: u64 = 1 << 29;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Registers {
    pub x: [u64; 31],
    pub pstate: u64,
}

pub type Arguments = [u64; 9];

#[derive(Debug, Eq, PartialEq)]
pub enum Call {
    AbsoluteTime,
    ContinuousTime,
    GetThreadData,
    SetThreadData(u64),
    Bsd { number: i32, args: Arguments },
    Mach { number: i32, args: Arguments },
}

#[derive(Debug, Eq, PartialEq)]
pub enum DecodeError {
    UnsupportedPlatformCall(u32),
    InvalidSelector(u64),
}

#[derive(Debug, Eq, PartialEq)]
pub enum BsdResult {
    Ok { x0: u64, x1: u64 },
    Err(std::num::NonZeroU32),
}

impl Registers {
    pub fn decode(&self) -> Result<Call, DecodeError> {
        let selector = self.x[16];
        // The two time traps can write w16, which zero-extends into x16.
        // Accept either canonical encoding and reject unrelated high bits.
        match selector {
            0x0000_0000_ffff_fffd | 0xffff_ffff_ffff_fffd => return Ok(Call::AbsoluteTime),
            0x0000_0000_ffff_fffc | 0xffff_ffff_ffff_fffc => return Ok(Call::ContinuousTime),
            PLATFORM_CALL => {
                return match self.x[3] as u32 {
                    2 => Ok(Call::SetThreadData(self.x[0])),
                    3 => Ok(Call::GetThreadData),
                    code => Err(DecodeError::UnsupportedPlatformCall(code)),
                };
            }
            _ => {}
        }

        let signed =
            i32::try_from(selector as i64).map_err(|_| DecodeError::InvalidSelector(selector))?;
        let mut args = [0; 9];
        if signed == 0 {
            let number =
                i32::try_from(self.x[0]).map_err(|_| DecodeError::InvalidSelector(self.x[0]))?;
            args[..8].copy_from_slice(&self.x[1..9]);
            return Ok(Call::Bsd { number, args });
        }
        args.copy_from_slice(&self.x[..9]);
        if signed < 0 {
            let number = signed
                .checked_neg()
                .ok_or(DecodeError::InvalidSelector(selector))?;
            Ok(Call::Mach { number, args })
        } else {
            Ok(Call::Bsd {
                number: signed,
                args,
            })
        }
    }

    pub fn complete_bsd(&mut self, result: BsdResult) {
        match result {
            BsdResult::Ok { x0, x1 } => {
                self.x[0] = x0;
                self.x[1] = x1;
                self.pstate &= !PSTATE_CARRY;
            }
            BsdResult::Err(errno) => {
                self.x[0] = u64::from(errno.get());
                self.pstate |= PSTATE_CARRY;
            }
        }
    }

    pub fn complete_mach(&mut self, result: u64) {
        self.x[0] = result;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_preserves_argument_order() {
        let mut registers = Registers::default();
        registers.x[..9].copy_from_slice(&[42, 1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(
            registers.decode(),
            Ok(Call::Bsd {
                number: 42,
                args: [1, 2, 3, 4, 5, 6, 7, 8, 0]
            })
        );
        registers.x[16] = 42;
        assert_eq!(
            registers.decode(),
            Ok(Call::Bsd {
                number: 42,
                args: [42, 1, 2, 3, 4, 5, 6, 7, 8]
            })
        );
        registers.x[16] = -42i64 as u64;
        assert_eq!(
            registers.decode(),
            Ok(Call::Mach {
                number: 42,
                args: [42, 1, 2, 3, 4, 5, 6, 7, 8]
            })
        );
    }

    #[test]
    fn time_platform_and_out_of_range_selectors() {
        let mut registers = Registers::default();
        for selector in [u64::from(-3i32 as u32), -3i64 as u64] {
            registers.x[16] = selector;
            assert_eq!(registers.decode(), Ok(Call::AbsoluteTime));
        }
        registers.x[16] = -4i64 as u64;
        assert_eq!(registers.decode(), Ok(Call::ContinuousTime));
        registers.x[16] = PLATFORM_CALL;
        registers.x[0] = 99;
        registers.x[3] = 2;
        assert_eq!(registers.decode(), Ok(Call::SetThreadData(99)));
        registers.x[3] = 3;
        assert_eq!(registers.decode(), Ok(Call::GetThreadData));
        registers.x[3] = 4;
        assert_eq!(
            registers.decode(),
            Err(DecodeError::UnsupportedPlatformCall(4))
        );
        for selector in [0x1_ffff_fffd, i32::MIN as i64 as u64, i64::MIN as u64] {
            registers.x[16] = selector;
            assert_eq!(
                registers.decode(),
                Err(DecodeError::InvalidSelector(selector))
            );
        }
    }

    #[test]
    fn bsd_results_only_change_the_defined_registers_and_carry() {
        let mut registers = Registers {
            pstate: 0x4000_0000,
            ..Registers::default()
        };
        registers.x[1] = 99;
        registers.complete_bsd(BsdResult::Err(std::num::NonZeroU32::new(22).unwrap()));
        assert_eq!(&registers.x[..2], &[22, 99]);
        assert_eq!(registers.pstate, 0x6000_0000);
        registers.complete_mach(5);
        assert_eq!(&registers.x[..2], &[5, 99]);
        assert_eq!(registers.pstate, 0x6000_0000);
        registers.complete_bsd(BsdResult::Ok { x0: 0, x1: 12 });
        assert_eq!(&registers.x[..2], &[0, 12]);
        assert_eq!(registers.pstate, 0x4000_0000);
    }
}
