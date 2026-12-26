//! ユーザー内ボトル連番リポジトリ（`SequenceRepository`）。
//!
//! 責務:
//! - `BEGIN IMMEDIATE` トランザクション内で、現在高水位の読み取り・連続 N 件の連番計算・
//!   ボトル挿入後の高水位前進更新を提供する。

use crate::clock::JstDateTime;
use crate::domain::id::UserId;
use crate::domain::values::SerialNumber;
use crate::error::{CoreError, DaoConversionError};
use crate::persistence::dao::sequence_dao;
use crate::persistence::transaction::WriteTransaction;
use std::num::NonZeroU32;

/// `user_bottle_sequences` 向けリポジトリ。
#[derive(Debug, Clone, Copy, Default)]
pub struct SequenceRepository;

impl SequenceRepository {
    /// 既存トランザクション内で次に割り当てる連続 `count` 件の `SerialNumber` を予約計算する。
    ///
    /// 注意:
    /// - `guard_honey_bottles_no_serial_reuse` トリガーの仕様に従い、この関数時点では
    ///   `user_bottle_sequences.last_serial` をまだ進めない。
    /// - 呼び出し元はすべての新規ボトルを `INSERT` した直後に、同一トランザクション内で必ず
    ///   `commit_last_serial_in_transaction` を呼び出して高水位を前進させること。
    pub async fn plan_next_serials_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        user_id: UserId,
        count: NonZeroU32,
    ) -> Result<Vec<SerialNumber>, CoreError> {
        let last_serial: u64 = sequence_dao::find_last_serial(wtx.conn(), user_id).await?;
        let count_u64: u64 = u64::from(count.get());
        let max_serial: u64 = last_serial.checked_add(count_u64).ok_or_else(|| {
            DaoConversionError::new(
                "serial_number",
                "u64",
                "serial_number arithmetic overflowed u64::MAX",
            )
        })?;
        // 事前に i64::MAX 上限を検査し、途中挿入でオーバーフローしないようにする。
        let max_vo: SerialNumber = SerialNumber::new(max_serial)?;
        let _ = max_vo.to_db_i64()?;

        let mut planned: Vec<SerialNumber> = Vec::with_capacity(count.get() as usize);
        for offset in 1..=count_u64 {
            let next_val: u64 = last_serial + offset;
            let serial: SerialNumber = SerialNumber::new(next_val)?;
            planned.push(serial);
        }
        Ok(planned)
    }

    /// 新規ボトル挿入完了後に、同一トランザクション内で高水位（`last_serial`）を前進させる。
    pub async fn commit_last_serial_in_transaction(
        wtx: &mut WriteTransaction<'_>,
        user_id: UserId,
        new_last_serial: SerialNumber,
        now: JstDateTime,
    ) -> Result<(), CoreError> {
        sequence_dao::advance_last_serial(wtx.conn(), user_id, new_last_serial, now).await
    }
}
