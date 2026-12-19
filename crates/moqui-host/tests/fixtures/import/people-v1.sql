INSERT INTO empl_position_class_party (empl_position_class_id,party_id,from_date) VALUES ('PROOF_CLASS','PROOF_PARTY','2024-01-01');
INSERT INTO empl_position_party (empl_position_id,party_id,role_type_id,from_date) VALUES ('PROOF_POS','PROOF_PARTY','Employee','2024-01-01');
INSERT INTO employment_benefit (party_relationship_id,benefit_type_id,from_date) VALUES ('PROOF_JOB','PROOF_BEN','2024-01-01');
INSERT INTO employment_salary (party_relationship_id,from_date,amount) VALUES ('PROOF_JOB','2024-01-01',22);
INSERT INTO pay_grade_salary (pay_grade_id,from_date,amount) VALUES ('PROOF_GRADE','2024-01-01',22);
INSERT INTO payroll_adj_calc_parameter (adj_calc_service_id,parameter_name,from_date,parameter_value) VALUES ('PROOF_ADJ','rate','2024-01-01','1');
INSERT INTO empl_position_class_skill (empl_position_class_id,skill_type_enum_id) VALUES ('PROOF_CLASS','PROOF_SKILL');
INSERT INTO employment_leave (party_relationship_id,from_date,thru_date) VALUES ('PROOF_JOB','2024-01-01','2024-01-02');
INSERT INTO employment_pay_history (party_relationship_id,pay_date,pay_amount) VALUES ('PROOF_JOB','2024-01-01',22);
INSERT INTO employment_pay_detail (employment_pay_detail_id,party_relationship_id,pay_date,amount,adj_calc_service_id) VALUES ('JAVA_PD_1','PROOF_JOB','2024-01-01',22,'PROOF_ADJ');
INSERT INTO payroll_garnish_min_wage (state_or_country_geo_id,time_period_type_id,from_date,minimum_wage,range_low,range_high) VALUES
('USA','PayrollWeek','2010-02-03 08:00',7.25,217.50,290),
('USA','PayrollBiWeek','2010-02-03 08:00',7.25,435,580),
('USA','PayrollSemiMonth','2010-02-03 08:00',7.25,471.25,628.33),
('USA','PayrollMonth','2010-02-03 08:00',7.25,942.50,1256.66)
